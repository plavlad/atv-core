import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApplication.shared.setActivationPolicy(.accessory)
        StatusItemManager.shared.setup()
        // No diagnostics listener or permissions dialog on startup.
        StatusItemManager.shared.startService()
    }

    func applicationWillTerminate(_ notification: Notification) {
        ProcessManager.shared.stopCore()
    }
}
