//! Declarative API shared by the registry, MCP and UI. No GUI handles or executable data.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Layout {
    Native,
    Stacked,
    Paired,
    Keys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Transform {
    X,
    Y,
    Z,
    Opacity,
    Scale,
    Rotation,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    #[serde(default)]
    pub(crate) order: u32,
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) layout: Layout,
    pub(crate) top_left: bool,
    key_navigation: Option<bool>,
    key_edit: Option<bool>,
    properties: Option<Vec<Transform>>,
    #[serde(default)]
    pub(crate) actions: Vec<String>,
    #[serde(default)]
    pub(crate) rows: Vec<Row>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timeline: Option<Vec<crate::timeline_ui::Group>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) preview: Option<Vec<crate::preview_ui::Group>>,
    #[serde(default = "default_menus", skip_serializing_if = "standard_menus")]
    pub(crate) menus: [crate::menu_ui::Header; 5],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dock: Option<crate::dock::Layout>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Row {
    pub(crate) property: Transform,
    pub(crate) layout: Layout,
}

fn default_menus() -> [crate::menu_ui::Header; 5] { crate::menu_ui::Header::DEFAULT }
fn standard_menus(menus: &[crate::menu_ui::Header; 5]) -> bool { *menus == default_menus() }

fn unique<T: PartialEq>(items: &[T]) -> bool {
    !items.is_empty() && items.len() <= 32 && items.iter().enumerate().all(|(i, item)| !items[..i].contains(item))
}

impl Profile {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !svvm_core::plugin::valid_id(&self.id) || !super::label(&self.label) {
            return Err("Invalid inspector ID or label".into());
        }
        if !unique(&self.menus) || self.timeline.as_ref().is_some_and(|v| !unique(v))
            || self.preview.as_ref().is_some_and(|v| !unique(v)) {
            return Err("UI groups must be non-empty and unique".into());
        }
        if let Some(dock) = &self.dock { dock.validate()?; }
        let fields = self.properties();
        if fields.iter().enumerate().any(|(i, p)| fields[..i].contains(p)) {
            return Err("Duplicate inspector property".into());
        }
        if self.rows.len() > fields.len() || self.rows.iter().enumerate().any(|(i, row)| {
            !fields.contains(&row.property) || self.rows[..i].iter().any(|r| r.property == row.property)
        }) {
            return Err("Unknown or duplicate inspector row".into());
        }
        Ok(())
    }

    pub(crate) fn key_navigation(&self) -> bool {
        self.key_navigation.unwrap_or(self.layout != Layout::Stacked)
    }

    pub(crate) fn key_edit(&self) -> bool {
        self.key_edit.unwrap_or(self.layout != Layout::Stacked)
    }

    pub(crate) fn properties(&self) -> &[Transform] {
        use Transform::*;
        self.properties.as_deref().unwrap_or(&[X, Y, Z, Opacity, Scale, Rotation])
    }
}

