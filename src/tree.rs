use crate::resolver::{DepKind, NodeKey, ResolveGraph};
use std::collections::BTreeSet;

pub fn render_tree(graph: &ResolveGraph) -> String {
    let mut out = String::new();
    let mut visited = BTreeSet::new();
    for (idx, root) in graph.roots.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        render_node(graph, root, None, "", true, true, &mut visited, &mut out);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_node(
    graph: &ResolveGraph,
    key: &NodeKey,
    edge_kind: Option<DepKind>,
    prefix: &str,
    is_last: bool,
    is_root: bool,
    visited: &mut BTreeSet<NodeKey>,
    out: &mut String,
) {
    let connector = if is_root {
        ""
    } else if is_last {
        "└── "
    } else {
        "├── "
    };

    let kind_tag = match edge_kind {
        None | Some(DepKind::Runtime) => "",
        Some(DepKind::Build) => "[build] ",
        Some(DepKind::Host) => "[host] ",
    };

    let platform_tag = if graph.is_cross {
        format!(" [{}]", key.platform)
    } else {
        String::new()
    };

    let repeated = !visited.insert(key.clone());
    let feat_summary = graph
        .nodes
        .get(key)
        .map(|n| n.features.summary())
        .unwrap_or_default();
    let feat_tag = if feat_summary.is_empty() {
        String::new()
    } else {
        format!(" ({})", feat_summary.join(", "))
    };
    let star = if repeated { " (*)" } else { "" };

    out.push_str(&format!(
        "{prefix}{connector}{kind_tag}{} v{}{platform_tag}{feat_tag}{star}\n",
        key.name, key.version
    ));

    if repeated {
        return;
    }

    if let Some(node) = graph.nodes.get(key) {
        let child_prefix = if is_root {
            String::new()
        } else if is_last {
            format!("{prefix}    ")
        } else {
            format!("{prefix}│   ")
        };

        let len = node.edges.len();
        for (i, edge) in node.edges.iter().enumerate() {
            render_node(
                graph,
                &edge.target,
                Some(edge.kind),
                &child_prefix,
                i + 1 == len,
                false,
                visited,
                out,
            );
        }
    }
}
