//! The boxes over the canvas that work across the selection, the page or every
//! page: batch rename, clean up, fill with content, find and replace, colour review
//! and system health.

pub(crate) mod batch_rename;
pub(crate) mod clean_up_box;
pub(crate) mod colour_review;
pub(crate) mod fill_box;
pub(crate) mod find;
pub(crate) mod system_health;

use crate::app::MastikApp;

/// The cards that open over the canvas's top, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TopCard {
    Find,
    ColourReview,
    SystemHealth,
    BatchRename,
    CleanUp,
    FillContent,
    ChartData,
}

impl TopCard {
    #[cfg(test)]
    pub(crate) const ALL: [TopCard; 7] = [
        TopCard::Find,
        TopCard::ColourReview,
        TopCard::SystemHealth,
        TopCard::BatchRename,
        TopCard::CleanUp,
        TopCard::FillContent,
        TopCard::ChartData,
    ];
}

impl MastikApp {
    /// Close every card over the canvas's top but `keep`, which is opening: they
    /// share one spot, and two would stack there. The one list every opener reads.
    pub(crate) fn close_top_cards(&mut self, keep: TopCard) {
        if keep != TopCard::Find {
            self.close_find();
        }
        if keep != TopCard::ColourReview {
            self.colour_review.open = false;
        }
        if keep != TopCard::SystemHealth {
            self.system_health = None;
        }
        if keep != TopCard::BatchRename {
            self.batch_rename = None;
        }
        if keep != TopCard::CleanUp {
            self.clean_up = None;
        }
        if keep != TopCard::FillContent {
            self.fill_content = None;
        }
        if keep != TopCard::ChartData {
            self.charts.data = None;
        }
    }

    /// Whether `card` is open.
    #[cfg(test)]
    pub(crate) fn top_card_open(&self, card: TopCard) -> bool {
        match card {
            TopCard::Find => self.find.open,
            TopCard::ColourReview => self.colour_review.open,
            TopCard::SystemHealth => self.system_health.is_some(),
            TopCard::BatchRename => self.batch_rename.is_some(),
            TopCard::CleanUp => self.clean_up.is_some(),
            TopCard::FillContent => self.fill_content.is_some(),
            TopCard::ChartData => self.charts.data.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each card over the canvas's top, opened by its own door, leaves it the
    /// only one open.
    /// flip: `close_top_cards` leaving `clean_up` alone → fails at the card
    /// opened after Clean up.
    #[test]
    fn one_card_over_the_canvas_top_at_a_time() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.insert_chart_at(
            mastik_core::kurbo::Point::new(400.0, 0.0),
            mastik_core::chart::Chart::sample(mastik_core::chart::ChartKind::Column),
        );
        let chart = app.session.selection.single().expect("fixture: the chart");
        for card in TopCard::ALL {
            match card {
                TopCard::Find => app.open_find(false),
                TopCard::ColourReview => app.open_colour_review(),
                TopCard::SystemHealth => app.open_system_health(),
                TopCard::BatchRename => app.open_batch_rename(&ctx, None),
                TopCard::CleanUp => app.open_clean_up(),
                TopCard::FillContent => app.open_fill_content(),
                TopCard::ChartData => app.open_chart_data(chart, (0, 0)),
            }
            let open: Vec<TopCard> = TopCard::ALL
                .into_iter()
                .filter(|c| app.top_card_open(*c))
                .collect();
            assert_eq!(open, [card], "after opening {card:?}");
        }
    }
}
