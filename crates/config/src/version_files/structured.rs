//! Evaluate the selector against the parsed document, then locate its literal in the source.
use super::Result;
use crate::Updater;
use serde_json::Value;
use serde_json_path::{JsonPath, NormalizedPath, PathElement};
use std::ops::Range;
use toml::de::{DeTable, DeValue};
use xpath_eval::{Document, EvaluationContext, Node, NodeKind};
use yaml_edit::{AsYaml, SyntaxKind, YamlNode};

const NO_LITERAL: &str = "Expected a single literal version string at the selected path.";

pub(super) fn span(source: &str, updater: Updater, key: &str) -> Result<Range<usize>> {
    optional_span(source, updater, key)?.ok_or_else(|| format!("{key}: selector matched no value."))
}

pub(super) fn optional_span(
    source: &str,
    updater: Updater,
    key: &str,
) -> Result<Option<Range<usize>>> {
    if updater == Updater::Xml {
        return xml(source, key);
    }
    selected_string(source, updater, key)?
        .map(|(value, token)| literal(source, token, super::compat::version_literal(&value)?))
        .transpose()
}

pub(super) fn replace_selected_string(
    source: &str,
    format: Updater,
    key: &str,
    version: &str,
) -> Result<(Range<usize>, String)> {
    let (value, token) = selected_string(source, format, key)?.ok_or(NO_LITERAL)?;
    if let Some(old) = super::compat::embedded_version(&value)? {
        return Ok((literal(source, token, old)?, version.into()));
    }
    Ok(whole_string(source, format, token, version))
}

/// A string preset replaces the complete scalar, including escaped or empty contents.
pub(super) fn replace_string(
    source: &str,
    format: Updater,
    key: &str,
    version: &str,
) -> Result<(Range<usize>, String)> {
    let (_, token) = selected_string(source, format, key)?.ok_or(NO_LITERAL)?;
    Ok(whole_string(source, format, token, version))
}

fn whole_string(
    source: &str,
    format: Updater,
    token: Range<usize>,
    version: &str,
) -> (Range<usize>, String) {
    let raw = source[token.clone()].trim_end_matches(['\r', '\n']);
    if raw.starts_with(['|', '>']) {
        // Keep the block header's spacing and comment after the new inline scalar.
        let header = raw.lines().next().unwrap();
        let suffix = header
            .find([' ', '\t'])
            .map_or("", |start| &header[start..]);
        return (
            token.start..token.start + raw.len(),
            format!("{version}{suffix}"),
        );
    }
    let quote = if format == Updater::Toml && (raw.starts_with("\"\"\"") || raw.starts_with("'''"))
    {
        3
    } else {
        usize::from(raw.starts_with(['\'', '"']))
    };
    (
        token.start + quote..token.start + raw.len() - quote,
        version.into(),
    )
}

fn selected_string(
    source: &str,
    updater: Updater,
    key: &str,
) -> Result<Option<(String, Range<usize>)>> {
    let path = JsonPath::parse(key).map_err(|e| e.to_string())?;
    if updater == Updater::Yaml {
        use serde::Deserialize;
        let stream: yaml_edit::YamlFile = source
            .parse()
            .map_err(|e: yaml_edit::YamlError| e.to_string())?;
        let mut documents = stream.documents();
        let mut found = None;
        for input in serde_yaml_ng::Deserializer::from_str(source) {
            let value = serde_yaml_ng::Value::deserialize(input).map_err(|e| e.to_string())?;
            let document = documents.next();
            if let Some(selected) = select(
                &serde_json::to_value(value).map_err(|e| e.to_string())?,
                &path,
                |location| yaml_token(&document.ok_or(NO_LITERAL)?, location),
            )? && found.replace(selected).is_some()
            {
                return Err(format!("{key}: selector matched multiple YAML documents."));
            }
        }
        return Ok(found);
    }
    let value = match updater {
        Updater::Json => serde_json::from_str(source).map_err(|e| e.to_string())?,
        Updater::Toml => toml::from_str(source).map_err(|e| e.to_string())?,
        _ => return Err("Expected a structured updater.".into()),
    };
    select(&value, &path, |location| {
        if updater == Updater::Json {
            json(source, location)
        } else {
            toml_span(source, location)
        }
    })
}

fn select(
    value: &Value,
    path: &JsonPath,
    token: impl FnOnce(&NormalizedPath) -> Result<Range<usize>>,
) -> Result<Option<(String, Range<usize>)>> {
    let Some(selected) = path
        .query_located(value)
        .at_most_one()
        .map_err(|e| format!("{path}: {e}"))?
    else {
        return Ok(None);
    };
    let value = selected.node().as_str().ok_or(NO_LITERAL)?;
    Ok(Some((value.to_owned(), token(selected.location())?)))
}

pub(super) fn literal(source: &str, token: Range<usize>, old: &str) -> Result<Range<usize>> {
    let raw = source.get(token.clone()).ok_or(NO_LITERAL)?;
    let mut matches = raw.match_indices(old);
    let (offset, _) = matches.next().ok_or(NO_LITERAL)?;
    if matches.next().is_some() {
        return Err(NO_LITERAL.into());
    }
    let start = token.start + offset;
    Ok(start..start + old.len())
}

fn json(source: &str, path: &NormalizedPath) -> Result<Range<usize>> {
    let tree = jsonc_parser::parse_to_ast(source, &Default::default(), &Default::default())
        .map_err(|e| e.to_string())?;
    let mut node = tree.value.as_ref().ok_or(NO_LITERAL)?;
    for segment in path.iter() {
        node = match segment {
            PathElement::Name(key) => {
                let mut fields = node
                    .as_object()
                    .ok_or(NO_LITERAL)?
                    .properties
                    .iter()
                    .filter(|p| p.name.as_str() == *key);
                let field = fields.next().ok_or(NO_LITERAL)?;
                if fields.next().is_some() {
                    return Err(format!("Duplicate JSON field '{key}'."));
                }
                &field.value
            }
            PathElement::Index(i) => node
                .as_array()
                .and_then(|a| a.elements.get(*i))
                .ok_or(NO_LITERAL)?,
        };
    }
    let token = &node.as_string_lit().ok_or(NO_LITERAL)?.range;
    Ok(token.start..token.end)
}

const SHARED_YAML: &str = "Cannot edit a shared YAML value through an anchor, alias or merge key.";

/// Check the original syntax because deserializing YAML resolves aliases.
pub(super) fn validate_yaml_edits(source: &str, edits: &[(Range<usize>, String)]) -> Result<()> {
    if edits.is_empty() || !(source.contains(['&', '*']) || source.contains("<<")) {
        return Ok(());
    }
    let file: yaml_edit::YamlFile = source
        .parse()
        .map_err(|e: yaml_edit::YamlError| e.to_string())?;
    for document in file.documents() {
        let root = document.as_node().unwrap();
        for (span, _) in edits {
            let range = yaml_edit::advanced::TextRange::new(
                (span.start as u32).into(),
                (span.end as u32).into(),
            );
            if !root.text_range().contains_range(range) {
                continue;
            }
            for node in root.covering_element(range).ancestors() {
                if node.kind() == SyntaxKind::ALIAS
                    || node
                        .children_with_tokens()
                        .any(|t| t.kind() == SyntaxKind::ANCHOR)
                {
                    return Err(SHARED_YAML.into());
                }
                if let Some(YamlNode::Mapping(mapping)) = YamlNode::from_syntax(node)
                    && mapping
                        .keys()
                        .any(|key| key.as_scalar().is_some_and(|s| s.value() == "<<"))
                {
                    return Err(SHARED_YAML.into());
                }
            }
        }
    }
    Ok(())
}

pub(super) fn yaml(source: &str, path: &NormalizedPath) -> Result<Range<usize>> {
    let document: yaml_edit::Document = source
        .parse()
        .map_err(|e: yaml_edit::YamlError| e.to_string())?;
    yaml_token(&document, path)
}

fn yaml_token(document: &yaml_edit::Document, path: &NormalizedPath) -> Result<Range<usize>> {
    let mut node = document
        .as_mapping()
        .map(YamlNode::Mapping)
        .or_else(|| document.as_sequence().map(YamlNode::Sequence))
        .or_else(|| document.as_scalar().map(YamlNode::Scalar))
        .ok_or(NO_LITERAL)?;
    for segment in path.iter() {
        node = match segment {
            PathElement::Name(key) => node.as_mapping().and_then(|m| m.get(*key)),
            PathElement::Index(i) => node.as_sequence().and_then(|a| a.get(*i)),
        }
        .ok_or(NO_LITERAL)?;
        if node.as_alias().is_some() {
            return Err(SHARED_YAML.into());
        }
    }
    let token = node.as_scalar().ok_or(NO_LITERAL)?.byte_range();
    Ok(token.start as usize..token.end as usize)
}

fn toml_span(source: &str, path: &NormalizedPath) -> Result<Range<usize>> {
    let root = DeTable::parse(source).map_err(|e| e.to_string())?;
    let root = toml::Spanned::new(root.span(), DeValue::Table(root.into_inner()));
    let mut node = &root;
    for segment in path.iter() {
        node = match segment {
            PathElement::Name(key) => node.get_ref().as_table().and_then(|t| t.get(*key)),
            PathElement::Index(i) => node.get_ref().as_array().and_then(|a| a.get(*i)),
        }
        .ok_or(NO_LITERAL)?;
    }
    Ok(node.span())
}

fn xml(source: &str, key: &str) -> Result<Option<Range<usize>>> {
    let tree = roxmltree::Document::parse(source).map_err(|e| e.to_string())?;
    xml_token(source, &tree, key, None)
}

pub(super) fn xml_literal(
    source: &str,
    tree: &roxmltree::Document,
    key: &str,
    select: fn(&str) -> Result<&str>,
) -> Result<Option<Range<usize>>> {
    xml_token(source, tree, key, Some(select))
}

type SelectLiteral = fn(&str) -> Result<&str>;

fn xml_token(
    source: &str,
    tree: &roxmltree::Document,
    key: &str,
    select: Option<SelectLiteral>,
) -> Result<Option<Range<usize>>> {
    let doc = xml_adapters::XmlDoc::from_roxmltree(tree);
    let namespace = |prefix: &str| {
        tree.root_element()
            .lookup_namespace_uri(Some(prefix))
            .map(str::to_owned)
    };
    let mut ctx = EvaluationContext::new(doc.root());
    ctx.namespaces = Some(&namespace);
    let expr = xpath_eval::parse(key).map_err(|e| e.to_string())?;
    let xpath_eval::Value::NodeSet(nodes) =
        xpath_eval::evaluate(&expr, &ctx).map_err(|e| e.to_string())?
    else {
        return Err("XPath must select a node.".into());
    };
    if nodes.is_empty() {
        return Ok(None);
    }
    let [selected] = nodes.as_slice() else {
        return Err(format!(
            "{key}: expected one XPath match, found {}.",
            nodes.len()
        ));
    };
    let element = match selected.kind() {
        NodeKind::Element => *selected,
        NodeKind::Text | NodeKind::Attribute => selected.parent().ok_or(NO_LITERAL)?,
        _ => return Err(NO_LITERAL.into()),
    };
    let offset = element.position().ok_or(NO_LITERAL)?.offset;
    let owner = tree
        .descendants()
        .find(|n| n.is_element() && n.range().start == offset)
        .ok_or(NO_LITERAL)?;
    let token = match selected.kind() {
        NodeKind::Attribute => {
            let name = selected.expanded_name().ok_or(NO_LITERAL)?;
            owner
                .attributes()
                .find(|a| {
                    a.name() == name.local_name && a.namespace() == name.namespace_uri.as_deref()
                })
                .ok_or(NO_LITERAL)?
                .range_value()
        }
        NodeKind::Text => {
            let index = element
                .children()
                .filter(|n| n.kind() == NodeKind::Text)
                .position(|n| n == *selected)
                .ok_or(NO_LITERAL)?;
            owner
                .children()
                .filter(|n| n.is_text())
                .nth(index)
                .ok_or(NO_LITERAL)?
                .range()
        }
        _ => {
            let mut children = owner.children().filter(|n| n.is_element() || n.is_text());
            let text = children.next().filter(|n| n.is_text()).ok_or(NO_LITERAL)?;
            if children.next().is_some() {
                return Err(NO_LITERAL.into());
            }
            text.range()
        }
    };
    if let Some(select) = select {
        return literal(source, token, select(&selected.string_value())?).map(Some);
    }
    if let Some(old) = super::compat::embedded_version(&selected.string_value())? {
        return literal(source, token, old).map(Some);
    }
    Ok(Some(token))
}
