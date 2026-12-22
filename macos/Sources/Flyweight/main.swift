import AppKit
import FlyweightCore

let rawArgs = Array(CommandLine.arguments.dropFirst())
let cli = CliArgs.parse(rawArgs)
let exePath = Bundle.main.executablePath ?? CommandLine.arguments[0]

if cli.mode == .install {
    let settings = AppSettings.load()
    do {
        try QuickActions.install(appExecutablePath: exePath, customPresets: settings.customPresets, settings: settings)
        exit(0)
    } catch {
        fputs("Failed to install Quick Actions: \(error.localizedDescription)\n", stderr)
        exit(1)
    }
}

if cli.mode == .uninstall {
    try? QuickActions.uninstall()
    exit(0)
}

let instance = SingleInstance()
for _ in 0..<3 {
    if instance.tryBecomePrimary() {
        break
    }
    if SingleInstance.send(message: cli.toMessage(), timeoutMs: 5000) {
        exit(0)
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = AppDelegate(cli: cli, instance: instance)
app.delegate = delegate
app.run()
