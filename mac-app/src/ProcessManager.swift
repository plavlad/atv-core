import Foundation

/// Consumes only the CLI's four-digit startup announcement. The rest of stdout
/// is discarded (not retained in a log); partial or oversized lines never match.
struct PairingPINReader {
    private var line: [UInt8] = []
    private var oversized = false

    mutating func consume(_ data: Data) -> String? {
        var result: String?
        for byte in data {
            if byte == 10 {
                if !oversized, let text = String(bytes: line, encoding: .ascii) {
                    let parts = text.components(separatedBy: ":")
                    if parts.count == 2, parts[0].trimmingCharacters(in: .whitespaces) == "PIN Code" {
                        let pin = parts[1].trimmingCharacters(in: .whitespacesAndNewlines)
                        if result == nil && pin.utf8.count == 4 && pin.utf8.allSatisfy({ (48...57).contains($0) }) {
                            result = pin
                        }
                    }
                }
                line.removeAll(keepingCapacity: true)
                oversized = false
            } else if line.count < 128 {
                line.append(byte)
            } else {
                oversized = true
            }
        }
        return result
    }
}

/// All lifecycle operations and state reads run on the AppKit main thread.
/// Only the worker draining stdout runs in the background.
final class ProcessManager {
    static let shared = ProcessManager()

    private var process: Process?
    private var quitting = false
    private var stopping = false
    private let executable: () -> URL?
    private let arguments: [String]
    private var pin: String?
    private(set) var lastIssue: String?

    init(executable: @escaping () -> URL? = ProcessManager.bundledCLI,
         arguments: [String] = ["--target", "mac", "--no-prompt", "--no-ui", "--no-open"]) {
        self.executable = executable
        self.arguments = arguments
    }

    /// The app is shipped with its CLI. Don't execute a random copy from the
    /// working directory or a stale system installation with incompatible flags.
    static func bundledCLI() -> URL? {
        guard let directory = Bundle.main.executableURL?.deletingLastPathComponent() else { return nil }
        let url = directory.appendingPathComponent("atv-cli")
        return FileManager.default.isExecutableFile(atPath: url.path) ? url : nil
    }

    var isProcessAlive: Bool { process?.isRunning == true }
    var currentPID: Int32? { isProcessAlive ? process?.processIdentifier : nil }
    var pairingPIN: String? { isProcessAlive && !stopping ? pin : nil }

    func startService(completion: @escaping (Bool) -> Void) {
        precondition(Thread.isMainThread)
        guard !quitting, !stopping else { completion(false); return }
        if isProcessAlive { completion(true); return }
        guard let url = executable() else {
            lastIssue = "应用中找不到 atv-cli。"
            completion(false)
            return
        }

        let child = Process()
        let pipe = Pipe()
        child.executableURL = url
        child.arguments = arguments
        child.standardOutput = pipe
        child.standardError = FileHandle.nullDevice
        child.standardInput = FileHandle.nullDevice

        child.terminationHandler = { [weak self] ended in
            DispatchQueue.main.async {
                guard let self, self.process === ended else { return }
                if !self.stopping && !self.quitting {
                    self.lastIssue = "进程已退出（状态码：\(ended.terminationStatus)）。"
                }
                self.process = nil
                self.pin = nil
            }
        }

        do {
            try child.run()
            process = child
            pin = nil
            lastIssue = nil
        } catch {
            lastIssue = "无法启动 atv-cli：\(error.localizedDescription)"
            completion(false)
            return
        }

        // Reading on a worker avoids both blocking AppKit and filling the pipe.
        let reader = pipe.fileHandleForReading
        DispatchQueue.global(qos: .utility).async { [weak self] in
            var parser = PairingPINReader()
            var receivedPIN = false
            while true {
                let data = reader.availableData
                if data.isEmpty { break }
                if !receivedPIN, let value = parser.consume(data) {
                    receivedPIN = true
                    DispatchQueue.main.async { [weak self] in
                        guard let self, self.process === child, child.isRunning, !self.stopping else { return }
                        self.pin = value
                    }
                }
            }
        }

        // Spawn is not the same as pairing, advertising, or remaining alive.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in
            completion(self?.process === child && child.isRunning && self?.stopping == false)
        }
    }

    func stopService(completion: @escaping (Bool) -> Void) {
        precondition(Thread.isMainThread)
        guard !stopping else { completion(false); return }
        guard let child = process, child.isRunning else {
            process = nil
            pin = nil
            completion(true)
            return
        }
        stopping = true
        pin = nil
        child.terminate()
        // Stop only this child, tolerate slow exit, and never block the menu.
        let deadline = DispatchTime.now() + 2.0
        func check() {
            if !child.isRunning {
                if self.process === child { self.process = nil }
                self.stopping = false
                completion(true)
            } else if DispatchTime.now() >= deadline {
                self.lastIssue = "进程尚未退出，请稍后重试。"
                self.stopping = false
                completion(false)
            } else {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05, execute: check)
            }
        }
        check()
    }

    func restartService(completion: @escaping (Bool) -> Void) {
        stopService { [weak self] stopped in
            guard let self, stopped, !self.quitting else { completion(false); return }
            self.startService(completion: completion)
        }
    }

    func stopCore() {
        precondition(Thread.isMainThread)
        quitting = true
        if let child = process, child.isRunning, !stopping { child.terminate() }
        pin = nil
    }
}
