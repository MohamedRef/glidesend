# Third-party notices

- **LocalSend** created the protocol GlideSend implements and publishes the reference app
  under Apache-2.0. Thanks to the maintainers and contributors for documenting the protocol
  and making interoperable implementations possible. GlideSend also adapts matching interface
  translations from LocalSend 1.19.0. [Specification](https://github.com/localsend/protocol) ·
  [Reference app and license](https://github.com/localsend/localsend/blob/main/LICENSE) ·
  [Upstream translations](https://github.com/localsend/localsend/tree/v1.19.0/app/assets/i18n)
- **Dioxus**, by the Dioxus contributors, is dual-licensed under MIT and Apache-2.0.
  GlideSend carries patches to `dioxus-desktop` and `dioxus-interpreter-js`. The Android
  bootstrap files in `android/gradle` are adapted from the Dioxus CLI 0.7.10 templates.
  [Upstream](https://github.com/DioxusLabs/dioxus) · [Patches and licenses](vendor/README.md)
- **Tao**, by the Tauri Programme in the Commons Conservancy, is licensed under Apache-2.0.
  GlideSend carries a patched copy. [Upstream](https://github.com/tauri-apps/tao) ·
  [Vendored license](vendor/tao/LICENSE)
- **Unicode CLDR** supplies localized month and weekday names. [CLDR project](https://cldr.unicode.org/)
- **Material Icons**, from Google, are used for interface glyphs and are licensed under
  Apache-2.0. [Source and license](https://github.com/google/material-design-icons)

Rust dependencies are pinned in [Cargo.lock](Cargo.lock). Their source distributions include
their original license terms.
