// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
impl Launcher {
    pub(super) fn render_logs_tab(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let mut console = div()
            .flex_1()
            .p(px(12.))
            .rounded(px(4.))
            .bg(rgb(t.bg_console))
            .border_1()
            .border_color(rgb(t.border))
            .flex()
            .flex_col()
            .gap(px(3.))
            .overflow_hidden()
            .text_size(px(12.))
            .text_color(rgb(t.text_dim));
        if self.ipc_logs.is_empty() && self.server_log_tail.is_empty() {
            console = console.child(
                div()
                    .text_color(rgb(t.text_muted))
                    .child("No IPC or server log entries yet."),
            );
        } else {
            for line in &self.ipc_logs {
                // These wrap: why the server stopped has to be readable in full.
                console = console.child(div().text_color(rgb(t.link)).child(line.clone()));
            }
            for line in &self.server_log_tail {
                console = console.child(div().truncate().child(line.clone()));
            }
        }

        card(t)
            .size_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(section_title(t, "WM_COPYDATA IPC & LAUNCHER LOGS"))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(rgb(t.text_muted))
                                    .child("Live client IPC handshakes (LAUNCHER_CLASS) and local Rust server output (data/rust_server.log)."),
                            ),
                    )
                    .child(
                        button(t, "clear-logs", "Clear Logs").on_click(cx.listener(
                            |view, _, _, cx| {
                                view.ipc_logs.clear();
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(console)
    }
}
