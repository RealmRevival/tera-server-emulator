// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use emu_launcher_ui::{components::*, shell};
mod logs;
mod news;

/// The TERA emblem: a gold-framed crystal on a deep blue tile.
fn emblem(t: &Theme) -> Div {
    div()
        .size(px(44.))
        .flex_none()
        .rounded(px(8.))
        .bg(rgb(0x132238))
        .border_1()
        .border_color(rgb(0x1F4E75))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(20.))
                .rounded(px(4.))
                .bg(rgb(0x1A3A57))
                .border_2()
                .border_color(rgb(t.gold))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(7.)).rounded_full().bg(rgb(t.accent_hover))),
        )
}

impl Launcher {
    fn tab_button(
        &self,
        t: &Theme,
        tab: Tab,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        nav_tab(t, id, label, self.tab == tab).on_click(cx.listener(move |view, _, _, cx| {
            view.tab = tab;
            cx.notify();
        }))
    }

    fn render_header(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let online = self.game_latency.is_some();
        let starting = self.startup.is_some() || (!online && self.local_server.is_some());
        let dot = if self.stopping || starting {
            t.warn
        } else if online {
            t.ok
        } else {
            t.err
        };
        let endpoint = format!("{}:{}", self.settings.host, self.settings.port);
        let label = if self.stopping {
            format!("{endpoint}  Stopping...")
        } else if starting {
            format!("{endpoint}  Starting...")
        } else {
            format!("{endpoint}  {}", probe::describe(self.game_latency))
        };
        let client_ready = self.settings.client_exe_path.is_file();
        let ipc = if self.running_clients > 0 {
            format!("IPC Active ({})", self.running_clients)
        } else {
            "IPC Standby".into()
        };
        let detail = div()
            .id("client-badge")
            .cursor_pointer()
            .text_size(px(11.5))
            .text_color(rgb(if client_ready { t.ok } else { t.warn }))
            .child(format!(
                "{}  \u{2022}  {ipc}",
                if client_ready {
                    "Client Ready"
                } else {
                    "Client Not Set \u{2014} click to browse"
                }
            ))
            .on_click(cx.listener(|view, _, _, cx| view.browse(cx)));
        let status = shell::header_status(
            t,
            "server-pill",
            dot,
            label,
            cx.listener(|view, _, _, cx| view.probe_now(cx)),
            detail,
        );
        let tabs = div()
            .h_full()
            .flex()
            .child(self.tab_button(t, Tab::News, "tab-news", "NEWS & SERVER", cx))
            .child(self.tab_button(t, Tab::Options, "tab-options", "SERVER OPTIONS", cx))
            .child(self.tab_button(t, Tab::Gm, "tab-gm", "GM COMMANDS", cx))
            .child(self.tab_button(t, Tab::Logs, "tab-logs", "IPC & LOGS", cx));
        shell::header(t, &self.brand, emblem(t), tabs, status)
    }

    fn render_footer(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let config = settings::CONFIG_PATH;
        let status = if self.message.is_empty() {
            format!("Config: {config}")
        } else {
            format!("Config: {config}  \u{2022}  {}", self.message)
        };
        let play_label = match self.settings.client_count {
            0 | 1 => format!("\u{25B6}  {}", self.brand.play_label),
            n => format!("\u{25B6}  {} ({n}x)", self.brand.play_label),
        };
        let update = self.update.as_ref().map(|found| {
            let label = if self.updating {
                format!("Updating to {}...", found.tag)
            } else {
                format!("\u{2B06}  Update to {}", found.tag)
            };
            button(t, "install-update", label)
                .text_color(rgb(t.gold))
                .on_click(cx.listener(|view, _, _, cx| view.install_update(cx)))
        });
        let actions = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .children(update)
            .child(
                button(t, "save-config", "Save Config")
                    .on_click(cx.listener(|view, _, _, cx| view.save_config(cx))),
            )
            .child(
                button(t, "stop-clients", "Stop Clients")
                    .on_click(cx.listener(|view, _, _, cx| view.stop_clients(cx))),
            )
            .child(
                play_button(t, "play", play_label)
                    .on_click(cx.listener(|view, _, _, cx| view.launch(cx))),
            );
        shell::footer(t, status, actions)
    }
}

impl Render for Launcher {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.theme();
        let page = match self.tab {
            Tab::News => self.render_news_tab(&t, cx).into_any_element(),
            Tab::Options => self.options.clone().into_any_element(),
            Tab::Gm => self.gm.clone().into_any_element(),
            Tab::Logs => self.render_logs_tab(&t, cx).into_any_element(),
        };
        shell::window_root(&t)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.blur())
            .child(self.render_header(&t, cx))
            .child(shell::accent_rule(&t))
            .children(crate::server::open_address(&self.settings).map(|address| {
                div()
                    .px(px(16.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(t.warn))
                    .child(format!(
                        "The local server listens on {address}. {}",
                        tera_assets::OPEN_SERVER_WARNING
                    ))
            }))
            .child(shell::body().child(page))
            .child(self.render_footer(&t, cx))
    }
}
