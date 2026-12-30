//! The empty workspace is a connection picker. No discovery, network access
//! or import is performed until a profile is explicitly tested or saved.

use super::{connection_form::ConnectionForm, icons};
use crate::root::{DbUi, Focus};
use crate::theme::metrics;
use dbui_app::domain::Driver;
use gpui::{div, img, prelude::*, px, Context, Div, FontWeight, Image, ImageFormat};
use std::sync::{Arc, LazyLock};

static MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../../assets/lagoon.png").to_vec(),
    ))
});

impl DbUi {
    pub(crate) fn new_profile(&mut self, driver: Driver, cx: &mut Context<Self>) {
        self.connection_picker_open = false;
        self.modal = Some(ConnectionForm::for_driver(driver));
        self.focus = Focus::Sidebar;
        cx.notify();
    }

    pub(crate) fn render_welcome(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let choices = Driver::ALL.map(|driver| {
            let hint = match driver {
                Driver::Postgres => "Server · 5432",
                Driver::MySql | Driver::MariaDb => "Server · 3306",
                Driver::Sqlite => "Local file",
                Driver::Redis => "Key browser · 6379",
                Driver::SqlServer => "Read only · 1433",
                Driver::MongoDb => "Read only · 27017",
            };
            div()
                .id(("start-profile", driver as usize))
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_3()
                .border_1()
                .border_color(t.border)
                .rounded_lg()
                .bg(t.panel)
                .hover(|s| s.bg(t.hover).border_color(t.accent))
                .cursor_pointer()
                .child(icons::database_icon(t.accent))
                .child(
                    div()
                        .flex_1()
                        .text_color(t.text)
                        .font_weight(FontWeight::MEDIUM)
                        .child(driver.label()),
                )
                .child(
                    div()
                        .text_color(t.text_muted)
                        .text_size(metrics::text_size_small())
                        .child(hint),
                )
                .child(div().text_color(t.text_muted).child("›"))
                .on_click(cx.listener(move |this, _, _, cx| this.new_profile(driver, cx)))
        });
        div()
            .flex()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .items_center()
            .justify_center()
            .bg(t.background)
            .child(
                div()
                    .id("welcome")
                    .flex()
                    .flex_col()
                    .items_center()
                    .w(metrics::scaled(352.))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .p_4()
                    .child(img(MARK.clone()).size(metrics::scaled(64.)))
                    .child(
                        div()
                            .mt_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(metrics::scaled(24.))
                            .text_color(t.text)
                            .child("AmberBeak"),
                    )
                    .child(
                        div()
                            .mt_1()
                            .mb_5()
                            .text_color(t.text_muted)
                            .child("Choose a database to connect"),
                    )
                    .child(div().flex().flex_col().w_full().gap_2().children(choices))
                    .child(
                        super::button("welcome-files", "Open CSV, Excel or JSON…", t, false)
                            .debug_selector(|| "welcome-files".into())
                            .mt_3()
                            .on_click(cx.listener(|this, _, _, cx| this.choose_data_files(cx))),
                    )
                    .child(
                        div()
                            .id("welcome-import")
                            .mt_4()
                            .py_1()
                            .px_2()
                            .text_color(t.accent)
                            .cursor_pointer()
                            .hover(|s| s.text_color(t.accent_hover))
                            .child("Import connections…")
                            .on_click(cx.listener(|this, _, _, cx| this.start_migration(cx))),
                    ),
            )
    }
}
