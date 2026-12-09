//! Agent grouping for the Library and project team views.

use std::collections::BTreeMap;

use crate::types::LibraryGroup;

/// The built-in agent groups, in display order (mirrors `GROUPS` in crates/crew/src/library).
pub const GROUPS: [&str; 6] = [
    "Engineering",
    "Product & design",
    "Quality",
    "Leadership",
    "C-level",
    "Marketing & growth",
];

/// Heading for agents without a group.
pub const NO_GROUP: &str = "Other";

/// Anything that may belong to a group.
pub trait Grouped {
    /// Group heading, if any.
    fn group(&self) -> Option<&str>;
    /// Item name.
    fn name(&self) -> &str;
}

impl Grouped for crate::types::AgentDef {
    fn group(&self) -> Option<&str> {
        self.group.as_deref()
    }
    fn name(&self) -> &str {
        &self.name
    }
}

impl Grouped for crate::types::CatalogItem {
    fn group(&self) -> Option<&str> {
        self.group.as_deref()
    }
    fn name(&self) -> &str {
        &self.name
    }
}

fn rank(g: &str) -> usize {
    if g == NO_GROUP {
        usize::MAX
    } else {
        GROUPS.iter().position(|x| *x == g).unwrap_or(GROUPS.len())
    }
}

/// Items under their group, in the built-in order; other groups follow alphabetically, ungrouped ones last.
pub fn by_group<T: Grouped>(items: &[T]) -> Vec<(String, Vec<&T>)> {
    let mut map: BTreeMap<String, Vec<&T>> = BTreeMap::new();
    for i in items {
        let g = i.group().filter(|g| !g.is_empty()).unwrap_or(NO_GROUP);
        map.entry(g.to_string()).or_default().push(i);
    }
    let mut out: Vec<_> = map.into_iter().collect();
    out.sort_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    out
}

/// One of your own groups with the items that belong to it.
#[derive(Debug)]
pub struct MineGroup<'a, T> {
    /// The group.
    pub group: &'a LibraryGroup,
    /// Its items, in item order.
    pub list: Vec<&'a T>,
}

/// Library layout: [`Layout::mine`] and the [`Layout::rest`] under their built-in group.
#[derive(Debug)]
pub struct Layout<'a, T> {
    /// Your own groups first, each with its agents.
    pub mine: Vec<MineGroup<'a, T>>,
    /// The rest under their built-in group.
    pub rest: Vec<(String, Vec<&'a T>)>,
}

/// Your own groups first (each with its agents), then the rest under their built-in group. User groups win.
pub fn layout_library<'a, T: Grouped>(items: &'a [T], groups: &'a [LibraryGroup]) -> Layout<'a, T> {
    let mut taken = std::collections::HashSet::new();
    let mine = groups
        .iter()
        .map(|g| {
            let list: Vec<&T> = items
                .iter()
                .filter(|i| g.agents.iter().any(|a| a == i.name()))
                .collect();
            taken.extend(list.iter().map(|i| i.name().to_string()));
            MineGroup { group: g, list }
        })
        .collect();
    let rest: Vec<&T> = items.iter().filter(|i| !taken.contains(i.name())).collect();
    let mut out: BTreeMap<String, Vec<&T>> = BTreeMap::new();
    for i in rest {
        let g = i.group().filter(|g| !g.is_empty()).unwrap_or(NO_GROUP);
        out.entry(g.to_string()).or_default().push(i);
    }
    let mut rest: Vec<_> = out.into_iter().collect();
    rest.sort_by(|(a, _), (b, _)| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    Layout { mine, rest }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct I(&'static str, Option<&'static str>);
    impl Grouped for I {
        fn group(&self) -> Option<&str> {
            self.1
        }
        fn name(&self) -> &str {
            self.0
        }
    }

    #[test]
    fn orders_built_in_groups_first_then_custom_then_ungrouped() {
        let items = [
            I("helper", None),
            I("cto", Some("C-level")),
            I("mine", Some("Data")),
            I("engineer", Some("Engineering")),
            I("tester", Some("Quality")),
            I("frontend", Some("Engineering")),
        ];
        let got: Vec<(String, Vec<&str>)> = by_group(&items)
            .into_iter()
            .map(|(g, l)| (g, l.iter().map(|i| i.0).collect()))
            .collect();
        let want = [
            ("Engineering", vec!["engineer", "frontend"]),
            ("Quality", vec!["tester"]),
            ("C-level", vec!["cto"]),
            ("Data", vec!["mine"]),
            ("Other", vec!["helper"]),
        ];
        assert_eq!(got.len(), want.len());
        for ((g, l), (wg, wl)) in got.iter().zip(want) {
            assert_eq!((g.as_str(), l), (wg, &wl));
        }
    }

    #[test]
    fn user_groups_win_in_the_library_layout() {
        let items = [
            I("a", Some("Engineering")),
            I("b", Some("Engineering")),
            I("c", None),
        ];
        let groups = [LibraryGroup {
            id: "g".into(),
            name: "Mine".into(),
            agents: vec!["b".into(), "zzz".into()],
        }];
        let l = layout_library(&items, &groups);
        assert_eq!(l.mine.len(), 1);
        assert_eq!(
            l.mine[0].list.iter().map(|i| i.0).collect::<Vec<_>>(),
            ["b"]
        );
        let rest: Vec<_> = l.rest.iter().map(|(g, v)| (g.as_str(), v.len())).collect();
        assert_eq!(rest, [("Engineering", 1), ("Other", 1)]);
    }
}
