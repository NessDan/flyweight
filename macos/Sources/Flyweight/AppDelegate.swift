import AppKit
import FlyweightCore

final class AppDelegate: NSObject, NSApplicationDelegate {
    private let initialCli: CliArgs
    private let instance: SingleInstance
    private var windowController: MainWindowController?
    private var pendingOpenUrls: [URL] = []

    init(cli: CliArgs, instance: SingleInstance) {
        self.initialCli = cli
        self.instance = instance
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        setupMenus()

        let settings = AppSettings.load()
        let tools = FFmpegLocator.find()

        var cli = initialCli
        if !pendingOpenUrls.isEmpty {
            cli.files.append(contentsOf: pendingOpenUrls.map { $0.path })
            pendingOpenUrls.removeAll()
        }

        let compact = !cli.files.isEmpty
        let controller = MainWindowController(
            settings: settings,
            settingsPath: AppSettings.defaultPath,
            tools: tools,
            compact: compact,
            onPresetsChanged: { [weak self] updated in self?.syncQuickActionsIfInstalled(updated) }
        )
        windowController = controller

        instance.startListening { [weak self] message in
            let req = CliArgs.fromMessage(message)
            DispatchQueue.main.async {
                self?.windowController?.handleRequest(req)
            }
        }

        controller.showInitial(compact: compact, cli: cli)
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        if let controller = windowController {
            var req = CliArgs()
            req.files = urls.map { $0.path }
            controller.handleRequest(req)
        } else {
            pendingOpenUrls.append(contentsOf: urls)
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationWillTerminate(_ notification: Notification) {
        instance.close()
        ChildProcessGuard.killAll()
    }

    private func setupMenus() {
        let mainMenu = NSMenu()

        // App menu
        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Install Finder Quick Actions", action: #selector(installQuickActions), keyEquivalent: "")
        appMenu.addItem(withTitle: "Remove Finder Quick Actions", action: #selector(removeQuickActions), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Flyweight", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appMenuItem.submenu = appMenu
        mainMenu.addItem(appMenuItem)

        // Edit menu (so Copy/Paste/Cut/Select All work in text fields)
        let editMenuItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editMenuItem.submenu = editMenu
        mainMenu.addItem(editMenuItem)

        NSApp.mainMenu = mainMenu
    }

    private func executablePath() -> String {
        Bundle.main.executablePath ?? ProcessInfo.processInfo.arguments[0]
    }

    private func syncQuickActionsIfInstalled(_ settings: AppSettings) {
        guard QuickActions.isInstalled() else { return }
        try? QuickActions.install(appExecutablePath: executablePath(), customPresets: settings.customPresets, settings: settings)
    }

    @objc private func installQuickActions() {
        let settings = AppSettings.load()
        do {
            try QuickActions.install(appExecutablePath: executablePath(), customPresets: settings.customPresets, settings: settings)
            let alert = NSAlert()
            alert.messageText = "Finder Quick Actions installed"
            alert.informativeText = "Right-click any video in Finder and choose Quick Actions to compress or trim it."
            alert.runModal()
        } catch {
            let alert = NSAlert()
            alert.messageText = "Couldn't install Finder Quick Actions"
            alert.informativeText = error.localizedDescription
            alert.alertStyle = .warning
            alert.runModal()
        }
    }

    @objc private func removeQuickActions() {
        try? QuickActions.uninstall()
        let alert = NSAlert()
        alert.messageText = "Finder Quick Actions removed"
        alert.informativeText = "Flyweight's Quick Actions were removed from Finder."
        alert.runModal()
    }
}
