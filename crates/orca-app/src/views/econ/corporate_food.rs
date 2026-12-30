use egui::{vec2, CornerRadius, CursorIcon, RichText, Stroke};

use super::{
    panel::{card, empty_state, rows, split_layout, table_row},
    EconDeskState, Feed,
};
use crate::theme::OrcaTheme;

pub fn render_corporate(ui: &mut egui::Ui, t: &OrcaTheme, state: &mut EconDeskState) {
    let gleif_note = state.provider_note("gleif");
    let ent_note = state.feed_note(Feed::Entities);
    let rel_note = state.feed_note(Feed::Relationships);

    split_layout(
        ui,
        960.0,
        0.50,
        320.0,
        700.0,
        12.0,
        state,
        |ui, state| {
            card(
                ui,
                t,
                "Legal Entities",
                Some("GLEIF"),
                |_| {},
                |ui| {
                    ui.small(format!("{gleif_note} · {ent_note}"));

                    let search_w = ui.available_width().max(80.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let has_q = !state.corporate_query.is_empty();
                        let edit_w = (search_w - if has_q { 28.0 } else { 0.0 }).max(60.0);
                        ui.add_sized(
                            vec2(edit_w, 26.0),
                            egui::TextEdit::singleline(&mut state.corporate_query)
                                .hint_text("Filter entity name, LEI, or ISO..."),
                        );
                        if has_q
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("x").size(10.5).color(t.muted()),
                                    )
                                    .fill(t.bar())
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(24.0, 26.0)),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                        {
                            state.corporate_query.clear();
                        }
                    });

                    if state.corporate_entities.is_empty() {
                        empty_state(
                            ui,
                            t,
                            "No legal entities loaded",
                            "Sync while connected to inspect GLEIF legal entity identifiers and jurisdictions.",
                            None,
                            false,
                        );
                        return;
                    }

                    let q = state.corporate_query.trim().to_ascii_lowercase();
                    let filtered: Vec<_> = state
                        .corporate_entities
                        .iter()
                        .filter(|e| {
                            q.is_empty()
                                || e.legal_name.to_ascii_lowercase().contains(&q)
                                || e.lei.to_ascii_lowercase().contains(&q)
                                || e.country_iso2
                                    .as_deref()
                                    .is_some_and(|c| c.to_ascii_lowercase().contains(&q))
                        })
                        .collect();

                    if filtered.is_empty() {
                        empty_state(
                            ui,
                            t,
                            "No matching entities",
                            "Clear or shorten your filter query to show loaded legal entities.",
                            None,
                            false,
                        );
                        return;
                    }

                    table_row(
                        ui,
                        t,
                        [("LEI", 0.38), ("Legal Name", 0.47), ("ISO", 0.15)],
                        true,
                        false,
                    );
                    let mut idx = 0usize;
                    rows(ui, "entities", &filtered, |ui, ent| {
                        table_row(
                            ui,
                            t,
                            [
                                (&ent.lei, 0.38),
                                (&ent.legal_name, 0.47),
                                (ent.country_iso2.as_deref().unwrap_or("N/A"), 0.15),
                            ],
                            false,
                            idx % 2 == 1,
                        );
                        idx += 1;
                    });
                },
            );
        },
        |ui, state| {
            card(
                ui,
                t,
                "Parent-Child Relationships",
                Some("Accounting consolidation != beneficial ownership"),
                |_| {},
                |ui| {
                    ui.small(rel_note);
                    if state.corporate_relationships.is_empty() {
                        empty_state(
                            ui,
                            t,
                            "No corporate relationships loaded",
                            "Accounting consolidation edges appear here when GLEIF relationship records are synced.",
                            None,
                            false,
                        );
                        return;
                    }
                    table_row(
                        ui,
                        t,
                        [
                            ("Child", 0.30),
                            ("Type", 0.20),
                            ("Parent", 0.30),
                            ("Status", 0.20),
                        ],
                        true,
                        false,
                    );
                    let mut idx = 0usize;
                    rows(
                        ui,
                        "relationships",
                        &state.corporate_relationships,
                        |ui, r| {
                            table_row(
                                ui,
                                t,
                                [
                                    (&r.child_lei, 0.30),
                                    (&r.relationship_type, 0.20),
                                    (&r.parent_lei, 0.30),
                                    (&r.status, 0.20),
                                ],
                                false,
                                idx % 2 == 1,
                            );
                            idx += 1;
                        },
                    );
                    ui.small("Accounting consolidation does not establish beneficial ownership.");
                },
            );
        },
    );
}
