//! The view of the Dashboards screen.

use gpui::prelude::*;
use gpui::{AnyElement, Context, div, px};

use crate::screen_view::ScreenView;
use crate::screens::ui::{card, heading, page};
use crate::tokens::Palette;

impl ScreenView {
    pub(crate) fn render_dashboards(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let locale = self.model.read(cx).locale;
        let empty = card(p)
            .p(px(18.))
            .gap(px(9.))
            .child(heading(locale.tr("dashboards.empty.title")))
            .child(div().child(locale.tr("dashboards.empty.text")));
        page().child(empty).into_any_element()
    }
}
