//! The Preferences tabs whose content isn't a list of stored settings: Desktop's Accounts
//! (`app/src/ui/preferences/accounts.tsx`) and Git (`git.tsx`) tabs.

use super::*;

impl Shell {
    pub(super) fn accounts_preferences(
        &self,
        colors: Palette,
        cx: &Context<Self>,
    ) -> gpui::AnyElement {
        self.account_picker(false, colors, cx)
    }
}

impl Shell {
    /// Desktop's About dialog (`app/src/ui/about`): the mark, the name and version, and links.
    pub(super) fn about_view(&self, colors: Palette) -> gpui::AnyElement {
        let link = |id: &'static str, label: &'static str, url: &'static str| {
            crate::controls::link_button(id, label, true, colors, move |_, _, cx| cx.open_url(url))
        };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .pt_2()
            // Desktop's About shows the app icon, then its heading in the content.
            .children(
                crate::controls::app_icon().map(|icon| gpui::img(icon).size(px(64.)).flex_none()),
            )
            .child(
                div()
                    .id("about-name")
                    .role(Role::Heading)
                    .aria_level(1)
                    .type_title()
                    .child(text!("About Desktop Native")),
            )
            .child(
                div()
                    .id("about-version")
                    .text_color(colors.muted)
                    .child(text!(format!(
                        "Version {} · {} · {}",
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::ARCH,
                        if cfg!(debug_assertions) {
                            "Debug"
                        } else {
                            "Release"
                        }
                    ))),
            )
            .child(
                div()
                    .id("about-description")
                    .text_color(colors.muted)
                    .child(text!("An unofficial native port of GitHub Desktop.")),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(link(
                        "about-notices",
                        "Third-party notices",
                        "https://github.com/crea7or/desktop-rs/blob/HEAD/native/THIRD-PARTY.md",
                    ))
                    .child(link(
                        "about-releases",
                        "Release notes",
                        "https://github.com/crea7or/desktop-rs/releases",
                    ))
                    .child(link(
                        "about-update",
                        "Check for updates",
                        "https://github.com/crea7or/desktop-rs/releases/latest",
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap_3()
                    // The port's own repository first, then the application it ports.
                    .child(link(
                        "about-port",
                        "Desktop Native on GitHub",
                        "https://github.com/crea7or/desktop-rs",
                    ))
                    .child(link(
                        "about-upstream",
                        "Original GitHub Desktop",
                        "https://github.com/desktop/desktop",
                    ))
                    .child(link(
                        "about-user-guides",
                        "User guides",
                        "https://docs.github.com/en/desktop",
                    )),
            )
            .into_any_element()
    }
}
