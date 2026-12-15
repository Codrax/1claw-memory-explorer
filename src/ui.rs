use crate::app::{App, Confirm, Editor, SharedForm, Tab};
use crate::memory;
use crate::theme::{self, Role, Scheme, chip, dialog, field_label, search_bar, segmented};
use eframe::egui::{self, CornerRadius, Margin, RichText, Stroke};
use std::collections::HashSet;

fn pane(sc: &Scheme) -> egui::Frame {
    egui::Frame::new().fill(sc.surface_container_low).inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 12 })
}

fn right_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 40.0), egui::Layout::right_to_left(egui::Align::Center), add);
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let sc = theme::scheme(ctx);
    drawer(app, ctx, &sc);
    egui::CentralPanel::default().frame(pane(&sc)).show(ctx, |ui| {
        egui::Frame::new().fill(sc.surface).corner_radius(CornerRadius::same(24)).inner_margin(Margin::same(20)).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                let name = app.agent.as_ref().map(|a| app.agent_name(a)).unwrap_or_default();
                theme::icon_tile(ui, &sc, "👤", 40.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(if name.is_empty() { "Pick an agent".to_string() } else { name }).size(20.0).color(sc.on_surface));
                    ui.label(RichText::new(app.ns.as_deref().map(|n| format!("namespace {n} · {} entries", app.entries.len())).unwrap_or_else(|| "no namespace".into())).small().color(sc.on_surface_variant));
                });
                right_row(ui, |ui| {
                    segmented(ui, &sc, &mut app.tab, &[(Tab::Entries, "Entries"), (Tab::Search, "Semantic search"), (Tab::Shared, "Shared")]);
                });
            });
            ui.add_space(12.0);
            match app.tab {
                Tab::Entries => entries(app, ui, &sc),
                Tab::Search => search(app, ui, &sc),
                Tab::Shared => shared(app, ui, &sc),
            }
        });
    });
    confirm_dialog(app, ctx, &sc);
    shared_dialog(app, ctx, &sc);
}

fn drawer(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    egui::SidePanel::left("nav").resizable(false).show_separator_line(false).exact_width(250.0).frame(sc.panel(sc.surface_container_low).inner_margin(Margin::symmetric(12, 12))).show(ctx, |ui| {
        field_label(ui, sc, &format!("AGENTS · {}", app.agents.len()));
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("agents").max_height(ui.available_height() * 0.45).show(ui, |ui| {
            for a in &app.agents {
                let sel = app.agent.as_deref() == Some(&a.id);
                if theme::nav_item(ui, sc, &format!("{}  {}", if a.is_active { "👤" } else { "⛔" }, a.name), sel, 38.0).clicked() {
                    pick = Some(a.id.clone());
                }
            }
        });
        if let Some(a) = pick {
            app.pick_agent(a);
        }
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            field_label(ui, sc, "NAMESPACES");
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 24.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.ns.is_some() && ui.add(sc.text_button("+ entry", sc.primary)).on_hover_text("new entry in this namespace").clicked() {
                    app.tab = Tab::Entries;
                    app.selected = None;
                    app.editor = Some(Editor { key: String::new(), value: String::new(), ttl: 0, new: true, original: String::new() });
                }
            });
        });
        let mut pick_ns = None;
        egui::ScrollArea::vertical().id_salt("ns").show(ui, |ui| {
            if app.namespaces.is_empty() && app.agent.is_some() {
                ui.label(RichText::new("This agent hasn't stored anything yet.").small().color(sc.on_surface_variant));
            }
            for n in &app.namespaces {
                let sel = app.ns.as_deref() == Some(n);
                let shared = app.shared.iter().any(|s| &s.namespace == n);
                let count = app.counts.get(n).map(|c| format!("  ·  {c}")).unwrap_or_default();
                let r = theme::nav_item(ui, sc, &format!("{}{n}{count}", if shared { "🔗 " } else { "" }), sel, 36.0);
                if r.clicked() {
                    pick_ns = Some(n.clone());
                }
            }
        });
        if let Some(n) = pick_ns {
            app.pick_ns(n);
        }
    });
}

fn entries(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    if app.ns.is_none() && app.editor.is_none() {
        ui.label(RichText::new("Pick a namespace on the left.").color(sc.on_surface_variant));
        return;
    }
    let now = chrono::Utc::now();
    let list_w = if app.editor.is_some() { (ui.available_width() * 0.45).max(320.0) } else { ui.available_width() };
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(list_w);
            ui.horizontal(|ui| {
                let w = ui.available_width() - 190.0;
                ui.allocate_ui(egui::vec2(w, 40.0), |ui| search_bar(ui, &mut app.filter, "key or value"));
                if ui.add(sc.tonal("💾 Export")).on_hover_text("json backup of this namespace, to Downloads").clicked() {
                    app.export();
                }
                if let Some(ns) = app.ns.clone()
                    && ui.add(sc.text_button("Delete…", sc.error)).on_hover_text("delete the whole namespace").clicked()
                {
                    app.confirm = Some(Confirm::Namespace(ns, String::new()));
                }
            });
            ui.add_space(6.0);
            let q = app.filter.to_lowercase();
            let mut open = None;
            egui::ScrollArea::vertical().id_salt("entries").auto_shrink([false, false]).show(ui, |ui| {
                for e in app.entries.iter().filter(|e| q.is_empty() || e.key.to_lowercase().contains(&q) || e.value.to_lowercase().contains(&q)) {
                    let sel = app.selected.as_deref() == Some(&e.key);
                    let fill = if sel { sc.secondary_container } else { sc.surface_container_low };
                    let r = egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&e.key).monospace().strong().color(sc.on_surface));
                            if memory::pretty(&e.value).is_some() {
                                chip(ui, sc, "json", Role::Secondary);
                            }
                            if let Some(t) = memory::ttl(e, now) {
                                chip(ui, sc, &t, if t == "expired" { Role::Error } else { Role::Tertiary });
                            }
                            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 18.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("{} · {}", memory::size(&e.value), memory::ago(&e.updated_at, now))).small().color(sc.on_surface_variant));
                            });
                        });
                        ui.add(egui::Label::new(RichText::new(memory::preview(&e.value, 120)).small().color(sc.on_surface_variant)).truncate());
                    });
                    if r.response.interact(egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(e.key.clone());
                    }
                    ui.add_space(4.0);
                }
            });
            if let Some(k) = open {
                app.open(&k);
            }
        });
        if app.editor.is_some() {
            ui.add_space(14.0);
            ui.vertical(|ui| editor(app, ui, sc));
        }
    });
}

fn editor(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    let Some(ed) = app.editor.as_mut() else { return };
    let mut save = false;
    let mut close = false;
    let mut delete = false;
    sc.card(1).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            field_label(ui, sc, if ed.new { "NEW ENTRY" } else { "ENTRY" });
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.add(sc.text_button("✖", sc.on_surface_variant)).clicked();
            });
        });
        if ed.new {
            ui.add(egui::TextEdit::singleline(&mut ed.key).font(egui::TextStyle::Monospace).hint_text("key").desired_width(f32::INFINITY));
        } else {
            ui.label(RichText::new(&ed.key).monospace().size(17.0).strong().color(sc.on_surface));
        }
        ui.add_space(6.0);
        let is_json = ed.value.trim_start().starts_with(['{', '[']);
        let bad_json = is_json && memory::pretty(&ed.value).is_none();
        egui::Frame::new().fill(sc.surface_container_highest).stroke(Stroke::new(1.0f32, if bad_json { sc.error } else { sc.outline_variant })).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(8)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("val").max_height((ui.available_height() - 150.0).max(160.0)).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(&mut ed.value).font(egui::TextStyle::Monospace).frame(false).desired_rows(12).desired_width(f32::INFINITY));
            });
        });
        ui.horizontal(|ui| {
            if bad_json {
                ui.label(RichText::new("⚠ looks like JSON but doesn't parse").small().color(sc.error));
            } else if is_json {
                ui.label(RichText::new("✔ valid JSON, saved compact").small().color(sc.success));
            }
            ui.label(RichText::new(memory::size(&ed.value)).small().color(sc.on_surface_variant));
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            field_label(ui, sc, "Forget after");
            segmented(ui, sc, &mut ed.ttl, &[(0, "never"), (3600, "1 h"), (86400, "1 day"), (604800, "7 days"), (2592000, "30 days")]);
        });
        ui.add_space(10.0);
        right_row(ui, |ui| {
            let changed = ed.new || ed.value != ed.original || ed.ttl != 0;
            save = ui.add_enabled(changed && !ed.key.trim().is_empty(), sc.filled("Save")).clicked();
            if !ed.new && ui.add(sc.text_button("Delete", sc.error)).clicked() {
                delete = true;
            }
        });
    });
    if save {
        app.save();
    }
    if delete && let Some(ed) = &app.editor {
        app.confirm = Some(Confirm::Entry(ed.key.clone()));
    }
    if close {
        app.editor = None;
        app.selected = None;
    }
}

fn search(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    ui.label(RichText::new("Search by meaning, not exact words: \"what does the user prefer for invoices?\" finds the right entry even if it never says \"invoice\".").color(sc.on_surface_variant));
    ui.add_space(8.0);
    let mut go = false;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.query).hint_text("ask the agent's memory something").margin(Margin::symmetric(14, 10)).desired_width(ui.available_width() - 260.0));
        go |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add(egui::DragValue::new(&mut app.top_k).range(1..=50).prefix("top "));
        go |= ui.add_enabled(app.ns.is_some(), sc.filled("🔍 Search")).clicked();
    });
    if go {
        app.search();
    }
    ui.add_space(10.0);
    if app.searched && app.hits.is_empty() && app.busy == 0 {
        ui.label(RichText::new("No matches in this namespace.").color(sc.on_surface_variant));
    }
    let max = app.hits.iter().map(|h| h.score).fold(0.0, f64::max).max(1e-9);
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for h in &app.hits {
            let r = egui::Frame::new().fill(sc.surface_container_low).corner_radius(CornerRadius::same(14)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(5), sc.surface_container_high);
                    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(120.0 * (h.score / max) as f32, 10.0)), CornerRadius::same(5), sc.primary);
                    ui.label(RichText::new(format!("{:.2}", h.score)).monospace().color(sc.on_surface_variant));
                    ui.label(RichText::new(&h.key).monospace().strong().color(sc.on_surface));
                });
                ui.add(egui::Label::new(RichText::new(memory::preview(&h.value, 200)).color(sc.on_surface_variant)).wrap());
            });
            if r.response.interact(egui::Sense::click()).clicked() {
                open = Some(h.key.clone());
            }
            ui.add_space(4.0);
        }
    });
    if let Some(k) = open {
        app.tab = Tab::Entries;
        app.open(&k);
    }
}

fn shared(app: &mut App, ui: &mut egui::Ui, sc: &Scheme) {
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(RichText::new("A shared namespace is memory several agents read and write together, like a team notebook. Agents not listed can't see it.").color(sc.on_surface_variant)).wrap());
    });
    ui.add_space(6.0);
    if ui.add(sc.filled("+  New shared namespace")).clicked() {
        app.shared_form = Some(SharedForm { id: None, name: "team-notes".into(), agents: app.agent.iter().cloned().collect() });
    }
    ui.add_space(10.0);
    let mut edit = None;
    let mut rm = None;
    for s in &app.shared {
        sc.card(0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("🔗 {}", s.namespace)).monospace().size(16.0).strong().color(sc.on_surface));
                chip(ui, sc, &format!("{} agents", s.agent_ids.len()), Role::Secondary);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 30.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(sc.text_button("Remove", sc.error)).clicked() {
                        rm = Some((s.id.clone(), s.namespace.clone()));
                    }
                    if ui.add(sc.tonal("Edit members")).clicked() {
                        edit = Some(s.clone());
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                for id in &s.agent_ids {
                    chip(ui, sc, &app.agent_name(id), Role::Neutral);
                }
            });
        });
        ui.add_space(6.0);
    }
    if let Some(s) = edit {
        app.shared_form = Some(SharedForm { id: Some(s.id), name: s.namespace, agents: s.agent_ids.into_iter().collect::<HashSet<_>>() });
    }
    if let Some((id, n)) = rm {
        app.confirm = Some(Confirm::Shared(id, n));
    }
}

fn shared_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some(mut f) = app.shared_form.take() else { return };
    let mut keep = !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut save = false;
    dialog(ctx, if f.id.is_some() { "Who can use it" } else { "New shared namespace" }, |ui| {
        ui.set_width(420.0);
        field_label(ui, sc, "Namespace");
        ui.add_enabled(f.id.is_none(), egui::TextEdit::singleline(&mut f.name).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        ui.add_space(8.0);
        field_label(ui, sc, "Agents");
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for a in &app.agents {
                let mut on = f.agents.contains(&a.id);
                if ui.checkbox(&mut on, &a.name).changed() {
                    if on {
                        f.agents.insert(a.id.clone());
                    } else {
                        f.agents.remove(&a.id);
                    }
                }
            }
        });
        ui.add_space(10.0);
        right_row(ui, |ui| {
            save = ui.add_enabled(!f.name.trim().is_empty() && !f.agents.is_empty(), sc.filled("Save")).clicked();
            if ui.add(sc.text_button("Cancel", sc.primary)).clicked() {
                keep = false;
            }
        });
    });
    if save {
        app.save_shared(f);
    } else if keep {
        app.shared_form = Some(f);
    }
}

fn confirm_dialog(app: &mut App, ctx: &egui::Context, sc: &Scheme) {
    let Some(mut c) = app.confirm.clone() else { return };
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut go = false;
    let title = match &c {
        Confirm::Entry(_) => "Delete entry?",
        Confirm::Namespace(..) => "Delete namespace?",
        Confirm::Shared(..) => "Remove shared namespace?",
    };
    dialog(ctx, title, |ui| {
        ui.set_width(420.0);
        let ok = match &mut c {
            Confirm::Entry(k) => {
                ui.label(RichText::new(format!("The agent forgets {k}. There's no undo.")).color(sc.on_surface_variant));
                true
            }
            Confirm::Namespace(n, typed) => {
                let count = app.counts.get(n.as_str()).copied().unwrap_or(0);
                ui.label(RichText::new(format!("Every entry in {n} ({count}) is deleted, with no undo. Export it first if you might want it back.")).color(sc.on_surface_variant));
                ui.add_space(6.0);
                field_label(ui, sc, "Type the namespace to confirm");
                ui.add(egui::TextEdit::singleline(typed).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
                typed == n
            }
            Confirm::Shared(_, n) => {
                ui.label(RichText::new(format!("{n} stops being shared between the listed agents.")).color(sc.on_surface_variant));
                true
            }
        };
        ui.add_space(12.0);
        right_row(ui, |ui| {
            go = ui.add_enabled(ok, sc.danger("Delete")).clicked();
            close |= ui.add(sc.text_button("Cancel", sc.primary)).clicked();
        });
    });
    if go {
        app.confirm = None;
        app.run_confirm(c);
    } else if close {
        app.confirm = None;
    } else {
        app.confirm = Some(c);
    }
}
