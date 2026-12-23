// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

impl Launcher {
    pub(super) fn render_news_tab(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .gap(px(12.))
            .child(self.changelog(t, cx))
            .child(
                div()
                    .w(px(340.))
                    .flex_none()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(self.server_connection(t, cx))
                    .child(self.options_summary(t, cx)),
            )
    }

    fn changelog(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let actions = vec![
            header_button(t, "refresh-changelog", "Refresh")
                .on_click(cx.listener(|view, _, _, cx| view.refresh_changelog(cx)))
                .into_any_element(),
        ];
        emu_launcher_ui::changelog_card(
            t,
            &self.branch,
            &self.commits,
            self.page,
            COMMITS_PER_PAGE,
            &self.changelog_scroll,
            actions,
            |view, next_page, cx| {
                view.page = next_page;
                cx.notify();
            },
            cx,
        )
    }

    fn server_connection(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let lang = self.settings.language.as_str();
        let language = div()
            .flex()
            .gap(px(4.))
            .children(["EUR", "USA", "GER"].map(|code| {
                segment_button(t, code, code, lang == code).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.settings.language = code.into();
                        cx.notify();
                    },
                ))
            }));
        let count = self.settings.client_count;
        let clients = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(
                page_button(t, "clients-dec", "\u{2212}", false, count <= 1).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.settings.client_count =
                            view.settings.client_count.saturating_sub(1).max(1);
                        cx.notify();
                    },
                )),
            )
            .child(
                value_box(t, count.to_string())
                    .flex_1()
                    .flex()
                    .justify_center(),
            )
            .child(
                page_button(t, "clients-inc", "+", false, count >= 4).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.settings.client_count = (view.settings.client_count + 1).min(4);
                        cx.notify();
                    },
                )),
            );
        let server_actions = if let Some(progress) = &self.startup {
            let pct = progress.percent.min(100);
            div().pt(px(2.)).child(
                div()
                    .id("server-startup-progress")
                    .w_full()
                    .h(px(33.))
                    .relative()
                    .overflow_hidden()
                    .rounded(px(t.radius))
                    .bg(rgb(t.bg_input))
                    .border_1()
                    .border_color(rgb(t.border))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(f32::from(pct) / 100.0))
                            .bg(rgb(t.accent)),
                    )
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(t.text_main))
                            .child(div().min_w_0().truncate().child(progress.stage.clone()))
                            .child(div().flex_none().child(format!("{pct}%"))),
                    ),
            )
        } else {
            let server_button = if self.stopping {
                "Stopping..."
            } else if self.local_server.is_some() {
                "Stop Local Server"
            } else {
                "Start Local Server"
            };
            div()
                .pt(px(2.))
                .flex()
                .gap(px(6.))
                .child(
                    button(t, "test-server", "Test Server")
                        .flex_1()
                        .on_click(cx.listener(|view, _, _, cx| view.probe_now(cx))),
                )
                .child(
                    button(t, "toggle-server", server_button)
                        .flex_1()
                        .on_click(cx.listener(|view, _, _, cx| view.toggle_local_server(cx))),
                )
        };
        let probe_color = if self.game_latency.is_some() {
            t.ok
        } else {
            t.text_muted
        };

        card(t)
            .flex_none()
            .child(card_header(t, "SERVER CONNECTION"))
            .child(
                card_body()
                    .child(field(t, "Server IP / Host", self.inputs.host.clone()))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(field(t, "Game Port", self.inputs.port.clone()))
                            .child(field(t, "Language", language)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(field(t, "Account Name", self.inputs.account.clone()))
                            .child(field(t, "Clients (1-4)", clients)),
                    )
                    .child(field(
                        t,
                        "Client Executable (TERA.exe)",
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                value_box(t, self.settings.client_exe_path.display().to_string())
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                button(t, "browse", "Browse")
                                    .on_click(cx.listener(|view, _, _, cx| view.browse(cx))),
                            ),
                    ))
                    .child(server_actions)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(probe_color))
                            .child(self.probe_summary()),
                    )
                    .children(
                        release::uses_default_catalog(&self.settings)
                            .then(|| self.geometry_row(t, cx)),
                    ),
            )
    }

    /// Whether terrain and walls are there, with the button to build them or to stop.
    fn geometry_row(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let color = match self.geometry {
            geometry::State::Installed => t.ok,
            geometry::State::Failed(_) => t.err,
            _ => t.text_muted,
        };
        let action = self.geometry.action().map(|label| {
            header_button(t, "geometry", label)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_geometry(cx)))
        });
        let kept = self.geometry_kept.as_ref();
        let remove = kept.filter(|_| self.geometry.abandoned()).map(|size| {
            header_button(t, "geometry-remove", format!("Remove {size}"))
                .on_click(cx.listener(|view, _, _, cx| view.remove_kept_geometry(cx)))
        });
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .text_size(px(11.5))
            .text_color(rgb(color))
            .child(div().flex_1().min_w_0().child(self.geometry.text()))
            .children(remove)
            .children(action)
    }

    fn options_summary(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let specs = catalog::server_options();
        let active =
            emu_launcher_core::options::active_labels(&specs, &self.settings.server_options);
        let players = if self.players.is_empty() {
            "none".into()
        } else {
            self.players
                .iter()
                .map(|p| format!("{} (Lv.{})", p.name, p.level))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let server = if self.bridge_online && !self.server_name.is_empty() {
            self.server_name.as_str()
        } else {
            "offline"
        };
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(12.))
            .text_color(rgb(t.text_main));
        if active.is_empty() {
            list = list.child(
                div()
                    .text_color(rgb(t.text_muted))
                    .child("All switches at their defaults."),
            );
        }
        for label in active.iter().take(4) {
            list = list.child(div().truncate().child(format!("\u{2022} {label}")));
        }
        if active.len() > 4 {
            list = list.child(format!("\u{2022} +{} more\u{2026}", active.len() - 4));
        }
        card(t)
            .flex_1()
            .min_h_0()
            .child(card_header(t, "SERVER OPTIONS"))
            .child(
                card_body()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_dim))
                            .child(format!("{} / {} active", active.len(), specs.len())),
                    )
                    .child(list)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(rgb(t.text_muted))
                            .truncate()
                            .child(format!(
                                "{server}  \u{2022}  clients {}  \u{2022}  online: {players}",
                                self.running_clients
                            )),
                    )
                    .child(
                        button(t, "configure-options", "Configure Server Options  \u{2192}")
                            .text_color(rgb(t.link))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.tab = Tab::Options;
                                cx.notify();
                            })),
                    ),
            )
    }
}
