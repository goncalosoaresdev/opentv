use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::ast::{Node, Template};
use crate::error::{BladeError, Result};
use crate::parser::parse_template;

/// Manages loading, layout composition (`@extends`/`@section`/`@yield`),
/// component lookup (`<x-name>`), and sub-10ms live hot-reload for `.blade.tv` files.
#[derive(Debug, Default)]
pub struct TemplateRegistry {
    views_dir: Option<PathBuf>,
    templates: HashMap<String, Template>,
    revision: u64,
}

impl TemplateRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_dir(views_dir: impl AsRef<Path>) -> Result<Self> {
        let mut reg = Self {
            views_dir: Some(views_dir.as_ref().to_path_buf()),
            templates: HashMap::new(),
            revision: 0,
        };
        reg.reload_all()?;
        Ok(reg)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn views_dir(&self) -> Option<&Path> {
        self.views_dir.as_deref()
    }

    /// Register an in-memory template (great for tests or embedded views).
    pub fn register_source(&mut self, name: &str, source: &str) -> Result<()> {
        let tpl = parse_template(name, source)?;
        self.templates.insert(name.to_string(), tpl);
        self.revision += 1;
        Ok(())
    }

    /// Register an AOT compile-time pre-parsed, pre-styled Blade template (zero runtime parsing!).
    pub fn register_compiled(&mut self, name: &str, nodes: Vec<Node>) {
        self.templates.insert(
            name.to_string(),
            Template {
                name: name.to_string(),
                extends: None,
                props: Vec::new(),
                nodes,
            },
        );
        self.revision += 1;
    }

    /// Re-scan and re-parse every `.blade.tv` file in `views_dir`.
    pub fn reload_all(&mut self) -> Result<usize> {
        let Some(root) = self.views_dir.clone() else {
            return Ok(0);
        };
        let mut loaded = HashMap::new();
        scan_dir(&root, &root, &mut loaded)?;
        let count = loaded.len();
        self.templates = loaded;
        self.revision += 1;
        Ok(count)
    }

    pub fn get(&self, name: &str) -> Option<&Template> {
        self.templates.get(name)
    }

    pub fn get_component(&self, component_name: &str) -> Option<&Template> {
        let key = format!("components.{component_name}");
        self.templates.get(&key)
    }

    /// Resolve `@extends` / `@section` / `@yield` into a single flattened node list.
    pub fn resolve(&self, name: &str) -> Result<Vec<Node>> {
        let tpl = self
            .templates
            .get(name)
            .ok_or_else(|| BladeError::NotFound {
                name: name.to_string(),
                path: self
                    .views_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<in-memory>".into()),
            })?;

        let Some(layout_name) = &tpl.extends else {
            return Ok(tpl.nodes.clone());
        };

        let mut sections: HashMap<String, Vec<Node>> = HashMap::new();
        for node in &tpl.nodes {
            if let Node::Section { name, body, .. } = node {
                sections.insert(name.clone(), body.clone());
            }
        }

        let layout_nodes = self.resolve(layout_name)?;
        Ok(inject_sections(layout_nodes, &sections))
    }
}

fn inject_sections(nodes: Vec<Node>, sections: &HashMap<String, Vec<Node>>) -> Vec<Node> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        match node {
            Node::Yield { name, default, .. } => {
                if let Some(body) = sections.get(&name) {
                    out.extend(body.clone());
                } else if let Some(def) = default {
                    out.push(Node::Text(def));
                }
            }
            Node::Element(mut el) => {
                el.children = inject_sections(el.children, sections);
                out.push(Node::Element(el));
            }
            Node::If {
                branches,
                else_branch,
                span,
            } => {
                let branches = branches
                    .into_iter()
                    .map(|(c, b)| (c, inject_sections(b, sections)))
                    .collect();
                let else_branch = inject_sections(else_branch, sections);
                out.push(Node::If {
                    branches,
                    else_branch,
                    span,
                });
            }
            Node::ForEach {
                collection,
                item_var,
                index_var,
                body,
                span,
            } => out.push(Node::ForEach {
                collection,
                item_var,
                index_var,
                body: inject_sections(body, sections),
                span,
            }),
            Node::ForElse {
                collection,
                item_var,
                index_var,
                body,
                empty,
                span,
            } => out.push(Node::ForElse {
                collection,
                item_var,
                index_var,
                body: inject_sections(body, sections),
                empty: inject_sections(empty, sections),
                span,
            }),
            other => out.push(other),
        }
    }
    out
}

fn scan_dir(root: &Path, dir: &Path, out: &mut HashMap<String, Template>) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir).map_err(|source| BladeError::Io {
        path: dir.display().to_string(),
        source,
    })?;

    for entry in entries {
        let entry = entry.map_err(|source| BladeError::Io {
            path: dir.display().to_string(),
            source,
        })?;
        let path = entry.path();
        if path.is_dir() {
            scan_dir(root, &path, out)?;
        } else if let Some(fname) = path.file_name().and_then(|s| s.to_str())
            && fname.ends_with(".blade.tv")
        {
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel_str = rel.to_string_lossy();
            let key = rel_str
                .strip_suffix(".blade.tv")
                .unwrap_or(&rel_str)
                .replace(['/', '\\'], ".");
            let source = std::fs::read_to_string(&path).map_err(|source| BladeError::Io {
                path: path.display().to_string(),
                source,
            })?;
            let tpl = parse_template(&key, &source)?;
            out.insert(key, tpl);
        }
    }
    Ok(())
}
