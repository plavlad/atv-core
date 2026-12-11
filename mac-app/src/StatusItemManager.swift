import AppKit

final class StatusItemManager: NSObject, NSMenuDelegate {
    static let shared = StatusItemManager()
    private let manager = ProcessManager.shared
    private var statusItem: NSStatusItem!
    private var menu: NSMenu!
    private weak var pinItem: NSMenuItem?
    private var timer: Timer?
    private var isBusy = false
    private var showText: Bool {
        get { UserDefaults.standard.object(forKey: "ShowStatusTextInBar") as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: "ShowStatusTextInBar") }
    }

    func setup() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = self
        statusItem.menu = menu
        menuNeedsUpdate(menu)
        refresh()
        // The user may open the menu before the CLI prints its PIN. Refresh
        // its existing label, including while AppKit is tracking the menu.
        let poll = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in self?.refresh() }
        RunLoop.main.add(poll, forMode: .common)
        timer = poll
    }

    private func refresh() {
        let running = manager.isProcessAlive
        let text = isBusy ? "处理中" : (running ? "进程运行中" : "已停止")
        statusItem.button?.image = NSImage(systemSymbolName: running ? "appletv.fill" : "appletv",
                                           accessibilityDescription: text)
        statusItem.button?.title = showText ? " " + text : ""
        statusItem.button?.toolTip = "Apple TV Remote · " + text
        pinItem?.isHidden = !running
        pinItem?.title = pairingTitle
    }

    private var pairingTitle: String {
        manager.pairingPIN.map { "配对 PIN：\($0)" } ?? "配对 PIN：等待接收进程报告"
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        func add(_ text: String, _ action: Selector? = nil, key: String = "", enabled: Bool = true) -> NSMenuItem {
            let item = NSMenuItem(title: text, action: action, keyEquivalent: key)
            item.target = self
            item.isEnabled = action != nil && enabled
            menu.addItem(item)
            return item
        }
        let running = manager.isProcessAlive
        _ = add("Apple TV Remote")
        if let pid = manager.currentPID {
            _ = add("接收进程运行中（PID \(pid)）")
        } else {
            _ = add("接收进程已停止")
        }
        pinItem = add(pairingTitle)
        pinItem?.isHidden = !running
        if let issue = manager.lastIssue { _ = add(issue) }
        _ = add("HTTP 诊断已关闭；不监测手机连接状态。")
        menu.addItem(.separator())
        if running {
            _ = add("停止接收进程 (Stop)", #selector(stopService), key: "s", enabled: !isBusy)
            _ = add("重新启动 (Restart)", #selector(restartService), enabled: !isBusy)
        } else {
            _ = add("启动接收进程 (Start)", #selector(startService), key: "s", enabled: !isBusy)
        }
        menu.addItem(.separator())
        _ = add("检查辅助功能权限…", #selector(checkPermissions))
        let show = add("在状态栏显示文字", #selector(toggleText))
        show.state = showText ? .on : .off
        _ = add("退出 Apple TV Remote", #selector(quit), key: "q")
    }

    private func perform(_ action: (@escaping (Bool) -> Void) -> Void) {
        guard !isBusy else { return }
        isBusy = true
        refresh()
        action { [weak self] _ in
            self?.isBusy = false
            self?.refresh()
        }
    }

    @objc func startService() { perform(manager.startService) }
    @objc private func stopService() { perform(manager.stopService) }
    @objc private func restartService() { perform(manager.restartService) }
    @objc private func checkPermissions() { AccessibilityHelper.checkAndPrompt(userInitiated: true) }
    @objc private func toggleText() { showText.toggle(); refresh() }
    @objc private func quit() { NSApplication.shared.terminate(nil) }
}
