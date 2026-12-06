// GlideSend in the Share menu (Finder's Share…, and any app that shares files). A thin shim, as
// macOS asks for an app extension here: it hands the shared files to the GlideSend app beside
// it, where they wait on the Devices page for the user to pick who gets them, as files shared
// on Android do. It shows no window of its own.
import Cocoa

private let fileURLType = "public.file-url"

@objc(GlideSendShareViewController)
final class GlideSendShareViewController: NSViewController {
    override func loadView() {
        view = NSView(frame: .zero)
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        let items = extensionContext?.inputItems as? [NSExtensionItem] ?? []
        let providers = items.flatMap { $0.attachments ?? [] }
            .filter { $0.hasItemConformingToTypeIdentifier(fileURLType) }
        // Kept in the order they were shared.
        var urls = [URL?](repeating: nil, count: providers.count)
        let group = DispatchGroup()
        for (index, provider) in providers.enumerated() {
            group.enter()
            provider.loadItem(forTypeIdentifier: fileURLType, options: nil) { item, _ in
                let url = (item as? URL) ?? (item as? Data).flatMap { URL(dataRepresentation: $0, relativeTo: nil) }
                DispatchQueue.main.async {
                    urls[index] = url
                    group.leave()
                }
            }
        }
        group.notify(queue: .main) {
            self.handOff(urls.compactMap { $0 }.filter { $0.isFileURL })
        }
    }

    /// Opens the files in the app this extension ships in (GlideSend.app/Contents/PlugIns/).
    private func handOff(_ urls: [URL]) {
        guard !urls.isEmpty else {
            finish(NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError))
            return
        }
        let app = Bundle.main.bundleURL
            .deletingLastPathComponent() // PlugIns
            .deletingLastPathComponent() // Contents
            .deletingLastPathComponent() // GlideSend.app
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.open(urls, withApplicationAt: app, configuration: config) { _, error in
            DispatchQueue.main.async { self.finish(error) }
        }
    }

    private func finish(_ error: Error?) {
        if let error = error {
            extensionContext?.cancelRequest(withError: error)
        } else {
            extensionContext?.completeRequest(returningItems: nil, completionHandler: nil)
        }
    }
}
