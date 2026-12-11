// Local lifecycle regression test. Uses only /bin/sh, /bin/sleep and /usr/bin/false.
// No real receiver, network listener, user preferences, or production log files.
import Foundation

func require(_ condition: @autoclosure () -> Bool, _ label: String) {
    if !condition() { fatalError(label) }
}
func wait(_ predicate: () -> Bool, _ label: String) {
    let end = Date().addingTimeInterval(4)
    while !predicate() && Date() < end {
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.01))
    }
    require(predicate(), label)
}
func completed(_ action: (@escaping (Bool) -> Void) -> Void) -> Bool {
    var result: Bool?
    action { result = $0 }
    wait({ result != nil }, "lifecycle completion timed out")
    return result!
}

var parser = PairingPINReader()
require(parser.consume(Data("fake PIN Code : 5678\nPIN Co".utf8)) == nil, "partial and false prefix")
require(parser.consume(Data("de    : 0123\r\n".utf8)) == "0123", "split line and leading zero")
require(parser.consume(Data("PIN Code: 99999\nPIN Code: １２３４\n".utf8)) == nil, "reject malformed PINs")
require(parser.consume(Data(("PIN Code:" + String(repeating: " ", count: 300) + "9999\n").utf8)) == nil, "oversize line")
require(parser.consume(Data("PIN Code: 1234\n".utf8)) == "1234", "recover at next newline")

let sh = URL(fileURLWithPath: "/bin/sh")
let manager = ProcessManager(executable: { sh },
                             arguments: ["-c", "printf 'PIN Code    : 0123\\n'; exec /bin/sleep 20"])
// A separate fixture shares the production executable name but isn't owned
// by this manager. Name-based sweeping would affect this harmless sentinel.
let fixtureDirectory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
try FileManager.default.createDirectory(at: fixtureDirectory, withIntermediateDirectories: false)
defer { try? FileManager.default.removeItem(at: fixtureDirectory) }
let namedSleeper = fixtureDirectory.appendingPathComponent("atv-cli")
try FileManager.default.createSymbolicLink(at: namedSleeper, withDestinationURL: URL(fileURLWithPath: "/bin/sleep"))
let sibling = Process()
sibling.executableURL = namedSleeper
sibling.arguments = ["20"]
try sibling.run()
defer { if sibling.isRunning { sibling.terminate(); sibling.waitUntilExit() } }
require(completed(manager.startService), "start completes without a diagnostic endpoint")
wait({ manager.pairingPIN == "0123" }, "owned PIN arrives through stdout")
let first = manager.currentPID
require(first != nil, "running PID")
require(completed(manager.startService) && first == manager.currentPID, "repeated start must not spawn twice")
require(completed(manager.restartService), "restart")
require(manager.currentPID != first && manager.currentPID != nil, "replace only the owned child")
wait({ manager.pairingPIN == "0123" }, "replacement PIN")
require(completed(manager.stopService), "stop")
require(manager.currentPID == nil && manager.pairingPIN == nil && !manager.isProcessAlive, "stopped clears state")
require(sibling.isRunning, "unrelated child survived stop and restart")
require(completed(manager.stopService), "idempotent stop")
manager.stopCore()
require(!completed(manager.startService), "no resurrection after quit")

let missing = ProcessManager(executable: { nil }, arguments: [])
require(!completed(missing.startService) && missing.lastIssue != nil, "missing binary is reported")
let failure = ProcessManager(executable: { URL(fileURLWithPath: "/usr/bin/false") }, arguments: [])
require(!completed(failure.startService), "exiting immediately must not report successful startup")
require(!failure.isProcessAlive && failure.lastIssue != nil, "startup failure summary")
// An unresponsive child must not freeze the menu or cause a second launch.
// The fixture ignores TERM and finishes by itself in four seconds.
let resistant = ProcessManager(executable: { sh },
    arguments: ["-c", "trap '' TERM; printf 'PIN Code    : 4567\\n'; exec /bin/sleep 4"])
require(completed(resistant.startService), "resistant fixture starts")
wait({ resistant.pairingPIN == "4567" }, "fixture installed TERM handler")
let originalPID = resistant.currentPID
var heartbeat = false
DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { heartbeat = true }
require(!completed(resistant.restartService), "restart must fail rather than duplicate a live child")
require(heartbeat && resistant.currentPID == originalPID, "menu stayed responsive and retained ownership")
wait({ !resistant.isProcessAlive }, "fixture ended naturally")
print("OK: PIN parsing, process lifecycle, restart, ownership, slow exit, failure, shutdown")
