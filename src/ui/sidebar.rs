//! Library categories, favorites and Places with their folder trees.

use super::*;

impl App {
    pub(super) fn sidebar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let lib = &self.library;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;

                section(ui, "Library");
                let all = NavRow::plain("All", Some(lib.len()), self.scope == Scope::All);
                if all.show(ui).clicked() {
                    actions.push(Action::Scope(Scope::All));
                }
                for group in Group::ALL {
                    let row = NavRow::plain(
                        group.label(),
                        Some(lib.group_count(group) as usize),
                        self.scope == Scope::Group(group),
                    );
                    if row.show(ui).clicked() {
                        actions.push(Action::Scope(Scope::Group(group)));
                    }
                }
                for (kind, text) in [(Kind::Loop, "Loops"), (Kind::OneShot, "One Shots")] {
                    let row = NavRow::plain(
                        text,
                        Some(lib.kind_count(kind) as usize),
                        self.scope == Scope::Kind(kind),
                    );
                    if row.show(ui).clicked() {
                        actions.push(Action::Scope(Scope::Kind(kind)));
                    }
                }

                section(ui, "Places");
                for (i, root) in self.places.iter().enumerate() {
                    // The library may still be the previous one while a new place
                    // is being indexed.
                    if i < lib.roots().len() && lib.roots()[i] == *root {
                        let id = Id::unique(("place", root));
                        self.folder_tree(ui, lib.root_folder(i), id, Some((i, lib.is_online(i))), actions);
                    } else {
                        NavRow::plain(&display_name(root), None, false).dim().show(ui);
                    }
                }
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Drop a folder here to add it")
                        .color(theme::SECTION)
                        .small(),
                );
            });
    }

    /// One folder and, when expanded, its subfolders. `place` is set for the
    /// top level: (index in places, online).
    pub(super) fn folder_tree(
        &self,
        ui: &mut Ui,
        folder: FolderId,
        id: Id,
        place: Option<(usize, bool)>,
        actions: &mut Vec<Action>,
    ) {
        let lib = &self.library;
        let f = lib.folder(folder);
        let selected = self.scope == Scope::Folder(folder);
        let offline = place.is_some_and(|(_, online)| !online);
        let text = if offline {
            format!("{} (offline)", f.name)
        } else {
            f.name.clone()
        };

        let row_actions = |resp: &egui::Response, actions: &mut Vec<Action>| {
            if resp.clicked() {
                actions.push(Action::Scope(Scope::Folder(folder)));
            }
            if let Some((index, _)) = place {
                resp.context_menu(|ui| {
                    if ui.button("Remove from Places").clicked() {
                        actions.push(Action::RemovePlace(index));
                    }
                });
            }
        };

        let row = NavRow {
            text: &text,
            count: None,
            selected,
            dimmed: offline,
        };
        if f.children.is_empty() {
            // Line up with folders that have an expand arrow.
            ui.horizontal(|ui| {
                ui.add_space(ui.spacing().icon_width + 2.0);
                let resp = row.show(ui);
                row_actions(&resp, actions);
            });
            return;
        }
        let state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let (_arrow, header, _body) = state.show_header(ui, |ui| row.show(ui)).body(|ui| {
            for &child in &f.children {
                let name = &lib.folder(child).name;
                self.folder_tree(ui, child, id.with(name), None, actions);
            }
        });
        row_actions(&header.inner, actions);
    }
}
