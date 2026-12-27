use super::{Command, Plugin, plugins};
use crate::shortcuts::Action;
use std::collections::HashMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Installed,
    Commands,
    Catalog,
    Packages,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    All,
    Enabled,
    Disabled,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Installed(usize),
    Command(usize, usize),
    Editor(usize),
    Catalog(usize, Option<usize>),
}

struct Installed {
    text: String,
    commands: Vec<(usize, String)>,
    status: Status,
    update: Option<usize>,
}

struct Offer {
    index: usize,
    installed: Option<usize>,
    text: String,
    category: usize,
}

pub(super) const PAGE_SIZE: usize = 12;
pub(super) const CATEGORY_PAGE: usize = 8;

#[derive(Default)]
pub(super) struct Browser {
    installed: Vec<Installed>,
    offers: Vec<Offer>,
    pub section: Section,
    pub workspace: bool,
    pub status: Status,
    pub categories: Vec<String>,
    pub category_start: usize,
    pub category: Option<usize>,
    pub updates_only: bool,
    pub updates: usize,
    pub loaded: bool,
    pub query: String,
    pub rows: Vec<Row>,
    pub start: usize,
    pub scroll: gpui::ScrollHandle,
}

pub(super) fn command_text(command: &Command) -> String {
    let mut text = format!("{} {} {} {}", command.name, command.id, command.description, command.kind);
    for group in &command.layout {
        text.push(' ');
        text.push_str(&group.title);
    }
    text.to_lowercase()
}

impl Browser {
    pub fn reindex(&mut self, plugins: &[Plugin], preferences: &HashMap<String, bool>, catalog: &[plugins::catalog::Entry]) {
        let mut ids = HashMap::with_capacity(plugins.len());
        self.installed = plugins.iter().enumerate().map(|(i, plugin)| {
            let info = &plugin.manifest.plugin;
            ids.insert(info.id.as_str(), i);
            let status = if plugin.enabled { Status::Enabled }
                else if preferences.get(&info.id) == Some(&true) { Status::Blocked }
                else { Status::Disabled };
            let commands = plugin.manifest.commands.iter().enumerate()
                .filter(|(_, cmd)| !(plugin.manifest.voice && cmd.id == "voice"))
                .map(|(j, cmd)| (j, command_text(cmd))).collect();
            let text = format!("{} {} {} {} {}", info.name, info.id, info.description, info.author, info.capabilities.join(" ")).to_lowercase();
            Installed { text, commands, status, update: None }
        }).collect();
        let previous = self.category.map(|index| self.categories[index].clone());
        self.categories.clear();
        self.offers.clear();
        self.updates = 0;
        for (index, entry) in catalog.iter().enumerate() {
            let installed = ids.get(entry.id.as_str()).copied();
            if let Some(i) = installed {
                let p = &plugins[i];
                if p.dir.as_os_str().is_empty() || !plugins::catalog::is_newer(&entry.version, &p.manifest.plugin.version) {
                    continue;
                }
                self.installed[i].update = Some(index);
                self.updates += 1;
            }
            self.categories.push(entry.category.clone());
            let text = format!("{} {} {} {}", entry.name, entry.id, entry.description, entry.category).to_lowercase();
            self.offers.push(Offer { index, installed, text, category: 0 });
        }
        self.categories.sort_unstable();
        self.categories.dedup();
        self.category = previous.and_then(|name| self.categories.binary_search(&name).ok());
        self.category_start = self.category.unwrap_or_default() / CATEGORY_PAGE * CATEGORY_PAGE;
        for offer in &mut self.offers {
            offer.category = self.categories.binary_search(&catalog[offer.index].category).unwrap();
        }
        let start = self.start;
        self.filter();
        self.start = start.min(self.rows.len().saturating_sub(1) / PAGE_SIZE * PAGE_SIZE);
    }

    pub fn update(&self, index: usize) -> Option<usize> {
        self.installed[index].update
    }

    pub fn page(&mut self, start: usize) {
        self.start = start;
        self.scroll.set_offset(Default::default());
    }

    pub fn single_command(&self) -> Option<(usize, usize)> {
        match self.rows.as_slice() {
            [Row::Command(plugin, command)] if self.section == Section::Commands && !self.query.trim().is_empty() =>
                Some((*plugin, *command)),
            _ => None,
        }
    }

    pub fn filter(&mut self) {
        self.page(0);
        self.rows.clear();
        let query = self.query.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
        let matches = |a: &str, b: &str| query.iter().all(|term| a.contains(term) || b.contains(term));
        match self.section {
            Section::Packages => {}
            Section::Catalog => {
                for offer in &self.offers {
                    if (!self.updates_only || offer.installed.is_some())
                        && self.category.is_none_or(|id| id == offer.category) && matches(&offer.text, "") {
                        self.rows.push(Row::Catalog(offer.index, offer.installed));
                    }
                }
            }
            Section::Installed | Section::Commands => {
                if self.section == Section::Commands && self.workspace {
                    for (i, (_, id, label)) in Action::ALL.iter().enumerate() {
                        if matches(id, label) { self.rows.push(Row::Editor(i)); }
                    }
                }
                for (i, plugin) in self.installed.iter().enumerate() {
                    if self.section == Section::Installed {
                        if self.status != Status::All && self.status != plugin.status { continue; }
                        if matches(&plugin.text, "") || plugin.commands.iter().any(|(_, cmd)| matches(&plugin.text, cmd)) {
                            self.rows.push(Row::Installed(i));
                        }
                    }
                    if plugin.status == Status::Enabled {
                        for (j, cmd) in &plugin.commands {
                            if matches(&plugin.text, cmd) { self.rows.push(Row::Command(i, *j)); }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn plugin(id: &str, enabled: bool) -> Plugin {
        Plugin {
            enabled,
            dir: id.into(),
            manifest: serde_json::from_value(json!({
                "plugin": {"id": id, "name": "Studio", "version": "1.0", "api_version": 1},
                "commands": [
                    {"id":"glow", "name":"発光", "kind":"shader", "entry":"glow.wgsl"},
                    {"id":"mask", "name":"マスク", "kind":"shader", "entry":"mask.wgsl"}
                ]
            })).unwrap(),
        }
    }

    #[test]
    fn command_search_combines_plugin_and_command_terms_without_exposing_blocked_actions() {
        let plugins = [plugin("a", true), plugin("b", false), plugin("c", false)];
        let mut browser = Browser::default();
        browser.reindex(&plugins, &HashMap::from([("b".into(), true)]), &[]);
        browser.section = Section::Commands;
        browser.query = "STUDIO　マスク  Shader".into();
        browser.filter();
        assert_eq!(browser.rows, [Row::Command(0, 1)]);
        assert_eq!(browser.single_command(), Some((0, 1)));
        browser.rows.push(Row::Editor(0));
        assert_eq!(browser.single_command(), None);
        browser.rows.remove(0);
        assert_eq!(browser.single_command(), None);
        browser.section = Section::Installed;
        browser.status = Status::Blocked;
        browser.filter();
        assert_eq!(browser.rows, [Row::Installed(1)]);
        browser.status = Status::Disabled;
        browser.filter();
        assert_eq!(browser.rows, [Row::Installed(2)]);
    }

    #[test]
    fn removing_results_clamps_the_page_and_new_searches_start_at_the_top() {
        let plugins = (0..=PAGE_SIZE).map(|i| plugin(&format!("org.demo.{i}"), false)).collect::<Vec<_>>();
        let mut browser = Browser::default();
        browser.reindex(&plugins, &HashMap::new(), &[]);
        browser.page(PAGE_SIZE);
        browser.reindex(&plugins[..PAGE_SIZE], &HashMap::new(), &[]);
        assert_eq!(browser.start, 0);
        browser.reindex(&plugins, &HashMap::new(), &[]);
        browser.page(PAGE_SIZE);
        browser.query = "org.demo.0".into();
        browser.filter();
        assert_eq!(browser.start, 0);
        assert_eq!(browser.rows, [Row::Installed(0)]);
    }

    #[test]
    fn catalog_excludes_bundled_and_current_versions_and_resets_removed_categories() {
        let mut embedded = plugin("embedded", true);
        embedded.dir.clear();
        let plugins = [plugin("old", false), plugin("latest", true), embedded];
        let entry = |id: &str, version: &str, category: &str| serde_json::from_value(json!({
            "id":id, "name":id, "version":version, "description":"", "category":category,
            "url":"", "sha256":""
        })).unwrap();
        let offers = [
            entry("latest", "1", "A"), entry("old", "1.1", "B"),
            entry("embedded", "2", "C"), entry("new", "1", "A"),
        ];
        let mut browser = Browser::default();
        browser.section = Section::Catalog;
        browser.reindex(&plugins, &HashMap::new(), &offers);
        assert_eq!(browser.rows, [Row::Catalog(1, Some(0)), Row::Catalog(3, None)]);
        browser.updates_only = true;
        browser.filter();
        assert_eq!(browser.rows, [Row::Catalog(1, Some(0))]);
        browser.updates_only = false;
        browser.category = Some(1);
        browser.reindex(&plugins, &HashMap::new(), &offers[1..2]);
        assert_eq!(browser.category, Some(0));
        browser.reindex(&plugins, &HashMap::new(), &offers[3..]);
        assert_eq!(browser.category, None);
        assert_eq!(browser.rows, [Row::Catalog(0, None)]);
    }
}
