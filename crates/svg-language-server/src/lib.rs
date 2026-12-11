//! Language-server implementation for SVG editing features.
//!
//! This crate wires together the shared workspace crates for catalog lookup,
//! linting, formatting, color handling, and reference resolution behind the
//! Language Server Protocol.

use std::{
    collections::HashMap,
    process::ExitCode,
    sync::{
        Arc, Mutex as StdMutex, OnceLock, RwLock as StdRwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::Value;
use tokio::sync::RwLock;
use tower_lsp_server::{
    Client, LanguageServer, LspService,
    jsonrpc::{Error as RpcError, Result},
    ls_types::{
        ClientCapabilities, CodeActionKind, CodeActionOrCommand, CodeActionParams,
        CodeActionProviderCapability, CodeActionResponse, Color, ColorInformation,
        ColorPresentation, ColorPresentationParams, ColorProviderCapability, CompletionItem,
        CompletionOptions, CompletionParams, CompletionResponse, ConfigurationItem,
        DidChangeConfigurationParams, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
        DidOpenTextDocumentParams, DocumentColorParams, DocumentFormattingParams, DocumentLink,
        DocumentLinkOptions, DocumentLinkParams, DocumentRangeFormattingParams,
        DocumentSymbolParams, DocumentSymbolResponse, Documentation, ExecuteCommandOptions,
        ExecuteCommandParams, FoldingRange, FoldingRangeParams, FoldingRangeProviderCapability,
        FormattingOptions, GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverContents,
        HoverParams, HoverProviderCapability, InitializeParams, InitializeResult,
        InitializedParams, InlayHint, InlayHintParams, Location, MarkupContent, MarkupKind,
        MessageType, OneOf, Position, PrepareRenameResponse, Range, ReferenceParams, RenameOptions,
        RenameParams, SelectionRange, SelectionRangeParams, SelectionRangeProviderCapability,
        SemanticTokens, SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensParams,
        SemanticTokensResult, SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo,
        TextDocumentContentChangeEvent, TextDocumentPositionParams, TextDocumentSyncCapability,
        TextDocumentSyncKind, TextEdit, Uri, WorkDoneProgressOptions, WorkspaceEdit,
    },
};
use url::Url;

mod clipboard;
mod closing_tags;
mod code_actions;
mod compat;
mod completion;
mod definition;
mod diagnostics;
mod folding;
mod formatting;
mod hover;
mod hover_settings;
mod http;
mod inlay_hints;
mod links;
mod logging;
mod path_sketches;

mod positions;
mod references;
mod rename;
mod selection;
mod semantic_tokens;
mod stylesheets;
mod svgwg_drift;
mod symbols;
mod transport;

use clipboard::{copy_text_to_system_clipboard, svg_data_uri};
use code_actions::{
    copy_data_uri_code_action, effective_suppression_row, suppression_code,
    suppression_code_actions_for_diagnostic,
};
use compat::{RuntimeCompat, fetch_runtime_compat};
use completion::{
    attribute_completion_items, child_element_completion_items, completion_trigger_characters,
    enclosing_element_name, existing_attribute_names, first_attribute_name_text,
    is_comment_like_context, is_embedded_non_svg_context, root_element_completion_items,
    style_completion_items, tag_element_name, value_completions,
};
use definition::{DefinitionContext, build_definition_context, stylesheet_definition_locations};
use diagnostics::publish_lint_diagnostics;
use hover::{
    UnsupportedAttributeHoverProfile, external_attribute_hover,
    format_attribute_hover_with_profile_name, format_class_hover, format_custom_property_hover,
    format_element_hover_with_profile, format_path_preview,
    format_unsupported_attribute_hover_with_profile_name, profile_lifecycle_hover_line,
};
use hover_settings::{HoverSettings, PathPreview, Section};
use logging::init_logging;
use path_sketches::{SketchCache, SketchScheduler};
use positions::{
    byte_col_to_utf16, byte_offset_for_position, position_for_byte_offset, u32_from_usize,
};
use stylesheets::{
    CachedStylesheet, ClassDefinitionHover, CustomPropertyDefinitionHover,
    class_definition_hovers_from_stylesheet, custom_property_definition_hovers_from_stylesheet,
    definition_response_from_locations, resolve_external_stylesheet,
};
use svg_tree::{
    deepest_node_at, find_ancestor_any, is_attribute_name_kind, is_attribute_node_kind,
};

/// Parsed document state: source text + tree-sitter tree.
///
/// Invariant: `tree` is always the parse result of `source`. Construct only
/// via [`SvgLanguageServer::update_document`].
pub(crate) struct DocumentState {
    pub(crate) version: i32,
    pub(crate) source: String,
    pub(crate) tree: tree_sitter::Tree,
    sketches: SketchCache,
}

/// Position key for color kind cache lookups.
#[derive(Clone, Debug, Hash, Eq, PartialEq)]
struct ColorPositionKey {
    uri: Uri,
    line: u32,
    character_utf16: u32,
}

type ColorKindCache = Arc<RwLock<HashMap<ColorPositionKey, svg_color::ColorKind>>>;

pub(crate) type StylesheetCache =
    Arc<StdRwLock<HashMap<String, Arc<OnceLock<Option<CachedStylesheet>>>>>>;
const COPY_DATA_URI_COMMAND: &str = "svg.copyDataUri";
const COPY_DATA_URI_ACTION_TITLE: &str = "Copy SVG as data URI";

/// The compatibility target the workspace configured, modelled as a real ADT
/// rather than a bare [`svg_data::SpecSnapshotId`].
///
/// This makes the configured target's *kind* explicit so each variant can carry
/// its own resolution rules and (eventually) its own constraint application:
///
/// - [`Snapshot`](ConfiguredTarget::Snapshot) — one of the four curated
///   snapshots, the historical default. Drives the snapshot-typed completion /
///   hover / lint pipeline directly.
/// - [`Edition`](ConfiguredTarget::Edition) — any edition-keyed inventory,
///   including the SVG 1.0 REC, SVG 1.1 PR, and the older SVG 2 CRs that have no
///   [`SpecSnapshotId`]. The existing pipeline is snapshot-typed, so an edition
///   is *also* resolved to a base snapshot (its nearest curated equivalent) for
///   the catalog lookups; the richer [`EditionId`] is retained so edition-keyed
///   inventory wiring can consume it.
/// - [`SvgNative`](ConfiguredTarget::SvgNative) — the SVG Native profile, an
///   SVG 2 subset. Resolves to the SVG 2 editor's draft base snapshot, with
///   profile constraints applied on top (see [`ProfileConfig::is_constrained`]).
#[derive(Clone)]
enum ConfiguredTarget {
    /// One of the four curated catalog snapshots.
    Snapshot(svg_data::SpecSnapshotId),
    /// An edition-keyed inventory addressed by its [`EditionId`].
    Edition(svg_data::inventory::EditionId),
    /// The SVG Native profile (an SVG 2 subset).
    SvgNative,
}

impl ConfiguredTarget {
    /// The base [`SpecSnapshotId`] that drives the snapshot-typed catalog
    /// pipeline (completion / hover / lint) for this target.
    ///
    /// Snapshots are themselves. Editions map to their nearest curated snapshot
    /// (the editor's draft for any SVG 2 edition, SVG 1.1 SE for the 1.x
    /// editions). SVG Native is an SVG 2 subset, so it bases on the SVG 2
    /// editor's draft.
    const fn base_snapshot(&self) -> svg_data::SpecSnapshotId {
        match self {
            Self::Snapshot(snapshot) => *snapshot,
            Self::Edition(edition) => edition_base_snapshot(edition),
            Self::SvgNative => svg_data::SpecSnapshotId::Svg2EditorsDraft,
        }
    }
}

/// A short, stable description of a configured target for tracing/logging.
fn describe_target(target: &ConfiguredTarget) -> String {
    match target {
        ConfiguredTarget::Snapshot(snapshot) => format!("snapshot:{}", snapshot.as_str()),
        ConfiguredTarget::Edition(edition) => match &edition.date {
            svg_data::inventory::EditionDate::Dated { date } => {
                format!("edition:{:?}:{date}", edition.series)
            }
            svg_data::inventory::EditionDate::EditorsDraft => {
                format!("edition:{:?}:editors-draft", edition.series)
            }
        },
        ConfiguredTarget::SvgNative => "profile:svg-native".to_owned(),
    }
}

/// Whether `edition` is one of the four curated [`SpecSnapshotId`] editions
/// (which the snapshot-typed catalog already models faithfully).
fn edition_is_curated_snapshot(edition: &svg_data::inventory::EditionId) -> bool {
    use svg_data::inventory::EditionId;
    [
        svg_data::SpecSnapshotId::Svg11Rec20030114,
        svg_data::SpecSnapshotId::Svg11Rec20110816,
        svg_data::SpecSnapshotId::Svg2Cr20181004,
        svg_data::SpecSnapshotId::Svg2EditorsDraft,
    ]
    .iter()
    .any(|snapshot| &EditionId::for_snapshot(*snapshot) == edition)
}

/// Map an [`EditionId`] onto the nearest curated [`SpecSnapshotId`] for the
/// snapshot-typed pipeline. SVG 1.0/1.1 editions collapse to SVG 1.1 SE; SVG 2
/// editions collapse to the editor's draft.
const fn edition_base_snapshot(
    edition: &svg_data::inventory::EditionId,
) -> svg_data::SpecSnapshotId {
    use svg_data::edition::Series;
    match edition.series {
        Series::Svg10 | Series::Svg11 => svg_data::SpecSnapshotId::Svg11Rec20110816,
        Series::Svg2 => svg_data::SpecSnapshotId::Svg2EditorsDraft,
    }
}

#[derive(Clone)]
struct ProfileConfig {
    /// What the workspace asked for, in its native kind.
    target: ConfiguredTarget,
    /// When true, the resolved base snapshot is used verbatim for every
    /// document; the root `<svg version="X">` attribute is ignored. Lets users
    /// pin a profile for workspaces that mix legacy and modern SVGs.
    force: bool,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            target: ConfiguredTarget::Snapshot(svg_lint::LintOptions::default().profile),
            force: false,
        }
    }
}

impl ProfileConfig {
    /// The base snapshot the workspace resolved to (ignoring per-document root
    /// `version`).
    const fn resolved(&self) -> svg_data::SpecSnapshotId {
        self.target.base_snapshot()
    }

    /// Whether this target additionally constrains the base snapshot (i.e. the
    /// SVG Native profile, which restricts the SVG 2 element/attribute set).
    /// Snapshots and editions impose no extra constraint beyond their base.
    const fn is_constrained(&self) -> bool {
        matches!(self.target, ConfiguredTarget::SvgNative)
    }

    /// The baked, spec-faithful [`Inventory`] for an [`Edition`] target, when
    /// the configured edition is *not* one of the four curated snapshots.
    ///
    /// [`Snapshot`]/[`SvgNative`] targets, and editions that coincide with a
    /// curated snapshot, return `None` — the curated catalog already models
    /// them faithfully, so there is nothing to restrict. A returned inventory is
    /// used as an *additive restriction* over the curated completion lists: only
    /// names the edition's inventory actually declares survive (see
    /// `restrict_attribute_items_to_inventory` /
    /// `restrict_child_items_to_inventory`).
    ///
    /// [`Snapshot`]: ConfiguredTarget::Snapshot
    /// [`Edition`]: ConfiguredTarget::Edition
    /// [`SvgNative`]: ConfiguredTarget::SvgNative
    fn edition_inventory(&self) -> Option<&'static svg_data::inventory::Inventory> {
        let ConfiguredTarget::Edition(edition) = &self.target else {
            return None;
        };
        // Editions that *are* a curated snapshot are already faithfully modelled
        // by the snapshot pipeline; only the additive (non-snapshot) editions
        // need an inventory restriction.
        if edition_is_curated_snapshot(edition) {
            return None;
        }
        svg_data::inventory::for_edition(edition)
    }

    /// The baked SVG Native constraint set to enforce, when this target is the
    /// SVG Native profile. `None` for snapshot/edition targets, which impose no
    /// reductive constraint beyond their base catalog. Used to drop completion
    /// items for constructs SVG Native does not support.
    fn native_constraints(&self) -> Option<&'static svg_data::profile::SvgNative> {
        self.is_constrained().then(svg_data::profile::svg_native)
    }

    /// The edition inventory to restrict against for this document.
    ///
    /// A document that declares a `version` resolving to an edition with no
    /// faithful snapshot (SVG 1.0) is restricted to that edition's inventory on
    /// top of its nearest-snapshot base — so an SVG 1.0 document is linted as
    /// SVG 1.0, not the SVG 1.1 snapshot its version collapses to. Document
    /// detection wins over the configured edition unless `force` is set; when
    /// neither applies, the configured edition target (if any) is used.
    fn active_edition_inventory(
        &self,
        doc: &DocumentState,
    ) -> Option<&'static svg_data::inventory::Inventory> {
        if !self.force
            && let Some(version) =
                svg_lint::extract_declared_version(&doc.tree, doc.source.as_bytes())
            && let Some(edition) = svg_data::edition_for_svg_version_attr(version)
        {
            return svg_data::inventory::for_edition(&edition);
        }
        self.edition_inventory()
    }

    fn lint_options_for(&self, doc: &DocumentState) -> svg_lint::LintOptions {
        svg_lint::LintOptions {
            profile: self.effective_profile_for(doc),
            native: self.native_constraints(),
            edition: self.active_edition_inventory(doc),
        }
    }

    fn effective_profile_for(&self, doc: &DocumentState) -> svg_data::SpecSnapshotId {
        svg_lint::effective_profile(
            &doc.tree,
            doc.source.as_bytes(),
            self.resolved(),
            self.force,
        )
    }
}

fn configured_profile(config: &Value) -> Option<&str> {
    config
        .get("svg")
        .and_then(Value::as_object)
        .and_then(|svg| svg.get("profile"))
        .and_then(Value::as_str)
}

fn configured_force_profile(config: &Value) -> bool {
    config
        .get("svg")
        .and_then(Value::as_object)
        .and_then(|svg| svg.get("force_profile"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Whether the client opted into the runtime svgwg drift check
/// (`svg.svgwg_drift_check`). Off by default: it contacts `api.w3.org` and
/// `api.github.com`, which users must consent to.
fn configured_drift_check(config: &Value) -> bool {
    config
        .get("svg")
        .and_then(Value::as_object)
        .and_then(|svg| svg.get("svgwg_drift_check"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Whether the client allows the runtime browser-compat refresh
/// (`svg.runtime_compat`). On by default: it fetches MDN BCD + web-features from
/// `unpkg.com` to overlay fresher support/baseline data onto the baked catalog.
/// Offline or privacy-sensitive sessions can set this to `false` to keep the
/// server fully local — hover and lint then use the baked compat data only.
fn configured_runtime_compat(config: &Value) -> Option<bool> {
    config
        .get("svg")
        .and_then(Value::as_object)
        .and_then(|svg| svg.get("runtime_compat"))
        .and_then(Value::as_bool)
}

/// Match a config string against the SVG Native profile aliases.
fn is_svg_native_profile(requested: &str) -> bool {
    let normalized = requested
        .trim()
        .to_ascii_lowercase()
        .replace(['_', ' '], "-");
    matches!(normalized.as_str(), "svg-native" | "svgnative" | "native")
}

/// Resolve an `svg.edition` config value into an [`EditionId`] with a baked
/// inventory.
///
/// Two surfaces are accepted:
/// - a **string** edition key (e.g. `"svg2-2016-09-15"`,
///   `"svg2-editors-draft"`), resolved through
///   [`svg_data::resolve_edition_id`] so the LSP and the rest of the crate share
///   one canonical key vocabulary (punctuation/case-insensitive); or
/// - an **object** `{ "series": "svg2", "date": "2016-09-15" }` for a dated
///   edition / `{ "series": "svg2", "editors_draft": true }` for the rolling
///   editor's draft.
///
/// Either way the result is returned only when
/// [`svg_data::inventory::for_edition`] has a baked inventory for it, so an
/// unknown edition falls back rather than silently selecting an empty catalog.
fn configured_edition(config: &Value) -> Option<svg_data::inventory::EditionId> {
    use svg_data::edition::Series;
    use svg_data::inventory::EditionId;

    let edition_value = config
        .get("svg")
        .and_then(Value::as_object)
        .and_then(|svg| svg.get("edition"))?;

    // String form delegates to svg-data's canonical key resolver. Every edition
    // it returns comes from the baked `EDITION_INVENTORIES`, so a baked
    // inventory is guaranteed (the `for_edition` check below is then a no-op).
    if let Some(key) = edition_value.as_str() {
        return svg_data::resolve_edition_id(key)
            .filter(|id| svg_data::inventory::for_edition(id).is_some());
    }

    let edition = edition_value.as_object()?;

    let series = match edition.get("series").and_then(Value::as_str)?.trim() {
        "svg10" | "svg1.0" | "1.0" => Series::Svg10,
        "svg11" | "svg1.1" | "1.1" => Series::Svg11,
        "svg2" | "svg2.0" | "2" | "2.0" => Series::Svg2,
        _ => return None,
    };

    let id = if edition
        .get("editors_draft")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        EditionId::editors_draft(series)
    } else {
        let date = edition.get("date").and_then(Value::as_str)?.trim();
        EditionId {
            series,
            date: svg_data::inventory::EditionDate::Dated {
                date: std::borrow::Cow::Owned(date.to_owned()),
            },
        }
    };

    // Curated snapshot editions are already represented by the snapshot
    // catalog, so they do not need an additive inventory to be accepted.
    if edition_is_curated_snapshot(&id) {
        return Some(id);
    }

    // Non-curated editions need a baked inventory to act as the authority.
    svg_data::inventory::for_edition(&id)
        .is_some()
        .then_some(id)
}

fn resolve_profile_config(config: &Value) -> (ProfileConfig, Option<String>) {
    let force = configured_force_profile(config);

    // Edition-keyed inventories (`svg.edition`) take precedence: they address
    // the additive universe beyond the four curated snapshots.
    if let Some(edition) = configured_edition(config) {
        return (
            ProfileConfig {
                target: ConfiguredTarget::Edition(edition),
                force,
            },
            None,
        );
    }

    let Some(requested) = configured_profile(config) else {
        return (
            ProfileConfig {
                force,
                ..ProfileConfig::default()
            },
            None,
        );
    };

    if is_svg_native_profile(requested) {
        return (
            ProfileConfig {
                target: ConfiguredTarget::SvgNative,
                force,
            },
            None,
        );
    }

    if let Some(resolved) = svg_data::resolve_profile_id(requested) {
        return (
            ProfileConfig {
                target: ConfiguredTarget::Snapshot(resolved),
                force,
            },
            None,
        );
    }

    (
        ProfileConfig {
            force,
            ..ProfileConfig::default()
        },
        Some(format!(
            "Unknown SVG profile `{requested}`; falling back to {}.",
            svg_lint::LintOptions::default().profile.as_str()
        )),
    )
}

fn token_range(doc: &DocumentState, position: Position) -> Option<Range> {
    let source = doc.source.as_bytes();
    let offset = byte_offset_for_position(source, position);
    let node = deepest_node_at(&doc.tree, offset);
    if node.child_count() > 0 || node.start_byte() == node.end_byte() {
        return None;
    }
    Some(Range::new(
        position_for_byte_offset(source, node.start_byte()),
        position_for_byte_offset(source, node.end_byte()),
    ))
}

fn apply_content_changes(text: &mut String, changes: &[TextDocumentContentChangeEvent]) {
    for change in changes {
        let Some(range) = change.range else {
            text.clone_from(&change.text);
            continue;
        };
        let start = byte_offset_for_position(text.as_bytes(), range.start).min(text.len());
        let end = byte_offset_for_position(text.as_bytes(), range.end).min(text.len());
        let (start, end) = (start.min(end), start.max(end));
        if text.is_char_boundary(start) && text.is_char_boundary(end) {
            text.replace_range(start..end, &change.text);
        } else {
            tracing::warn!(?range, "ignoring an edit that splits a character");
        }
    }
}

fn code_action_requested(action: &CodeActionOrCommand, only: Option<&[CodeActionKind]>) -> bool {
    let Some(only) = only else {
        return true;
    };
    let CodeActionOrCommand::CodeAction(action) = action else {
        return false;
    };
    let Some(kind) = action.kind.as_ref() else {
        return false;
    };
    only.iter().any(|wanted| {
        kind.as_str() == wanted.as_str()
            || kind
                .as_str()
                .strip_prefix(wanted.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

fn server_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(
            TextDocumentSyncKind::INCREMENTAL,
        )),
        color_provider: Some(ColorProviderCapability::Simple(true)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        definition_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        execute_command_provider: Some(ExecuteCommandOptions {
            commands: vec![COPY_DATA_URI_COMMAND.to_owned()],
            ..Default::default()
        }),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_range_formatting_provider: Some(OneOf::Left(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        })),
        document_link_provider: Some(DocumentLinkOptions {
            resolve_provider: Some(false),
            work_done_progress_options: WorkDoneProgressOptions::default(),
        }),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                legend: semantic_tokens::semantic_tokens_legend(),
                full: Some(SemanticTokensFullOptions::Bool(true)),
                range: None,
                work_done_progress_options: WorkDoneProgressOptions::default(),
            },
        )),
        inlay_hint_provider: Some(OneOf::Left(true)),
        completion_provider: Some(CompletionOptions {
            trigger_characters: Some(completion_trigger_characters()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Wrap hover text in the markup kind the client advertised.
///
/// The text is written as Markdown throughout; a client that did not offer
/// Markdown gets it rendered down to plain text rather than shown the syntax.
fn hover_in(kind: MarkupKind, value: String) -> Hover {
    let value = match kind {
        MarkupKind::Markdown => value,
        MarkupKind::PlainText => hover::to_plain_text(&value),
    };
    Hover {
        contents: HoverContents::Markup(MarkupContent { kind, value }),
        range: None,
    }
}

async fn resolve_external_stylesheet_off_thread(
    stylesheet_cache: &StylesheetCache,
    base_uri: &Uri,
    href: String,
) -> Option<(CachedStylesheet, bool)> {
    let stylesheet_cache = stylesheet_cache.clone();
    let base_uri = base_uri.clone();
    tokio::task::spawn_blocking(move || {
        resolve_external_stylesheet(&stylesheet_cache, &base_uri, &href)
    })
    .await
    .unwrap_or_else(|err| {
        tracing::warn!(error = %err, "stylesheet resolution task failed");
        None
    })
}

fn completion_response(items: Vec<CompletionItem>) -> Option<CompletionResponse> {
    (!items.is_empty()).then_some(CompletionResponse::Array(items))
}

fn attribute_wrapper_ancestor(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    let mut cursor = node;
    loop {
        let kind = cursor.kind();
        if is_attribute_node_kind(kind) {
            return Some(cursor);
        }
        cursor = cursor.parent()?;
    }
}

/// Restrict attribute completion `items` to attributes the edition `inventory`
/// attaches to `elem_name` via its `(element, attribute)` edges.
///
/// This is the additive inventory wiring for an edition target: the curated
/// catalog may surface modern HTML/CSS attributes the older edition never
/// defined, so we drop any item the edition's spec-faithful inventory does not
/// declare for this element. When the inventory knows nothing about the element
/// (no edges), the list is left as-is rather than emptied — an unknown element
/// is not evidence that *no* attribute applies.
fn restrict_attribute_items_to_inventory(
    items: &mut Vec<CompletionItem>,
    inventory: &svg_data::inventory::Inventory,
    elem_name: &str,
) {
    let allowed: std::collections::HashSet<&str> = inventory
        .attributes_for_element(elem_name)
        .map(|attribute| attribute.name)
        .collect();
    if allowed.is_empty() {
        return;
    }
    items.retain(|item| allowed.contains(item.label.as_str()));
}

/// Restrict child-element completion `items` to elements the edition `inventory`
/// declares. Mirrors [`restrict_attribute_items_to_inventory`]: an empty
/// inventory element set leaves the list untouched.
fn restrict_child_items_to_inventory(
    items: &mut Vec<CompletionItem>,
    inventory: &svg_data::inventory::Inventory,
) {
    let allowed: std::collections::HashSet<&str> = inventory
        .elements
        .iter()
        .map(|element| element.name)
        .collect();
    if allowed.is_empty() {
        return;
    }
    items.retain(|item| allowed.contains(item.label.as_str()));
}

/// Drop attribute completion `items` that SVG Native does not support on
/// `elem_name`. An attribute is removed when the profile records it as fully
/// unsupported (as an attribute or a presentation property), or when it is
/// `SupportedOnly` on a fixed set of elements that does not include `elem_name`.
fn restrict_attribute_items_to_native(
    items: &mut Vec<CompletionItem>,
    native: &svg_data::profile::SvgNative,
    elem_name: &str,
) {
    use svg_data::profile::{ConstraintKind, ConstraintScope};
    items.retain(|item| {
        let name = item.label.as_str();
        let unsupported = native.is_unsupported(ConstraintKind::Attribute, name)
            || native.is_unsupported(ConstraintKind::Property, name);
        if unsupported {
            return false;
        }
        // `SupportedOnly { Elements }` is an allowlist of bearer elements; drop
        // the item when this element is not among them. Other scope shapes
        // (values/units/image-formats) constrain the *value*, not whether the
        // attribute applies, so they do not gate completion here.
        for kind in [ConstraintKind::Attribute, ConstraintKind::Property] {
            if let Some(ConstraintScope::Elements { names }) = native.supported_only(kind, name)
                && !names.contains(&elem_name)
            {
                return false;
            }
        }
        true
    });
}

/// Drop element completion `items` for elements SVG Native does not support.
fn restrict_element_items_to_native(
    items: &mut Vec<CompletionItem>,
    native: &svg_data::profile::SvgNative,
) {
    use svg_data::profile::ConstraintKind;
    items.retain(|item| !native.is_unsupported(ConstraintKind::Element, item.label.as_str()));
}

fn tag_resolves_to_svg(node: tree_sitter::Node<'_>, source: &[u8]) -> bool {
    let tag = if matches!(node.kind(), "start_tag" | "self_closing_tag" | "end_tag") {
        Some(node)
    } else {
        let mut cursor = node.walk();
        node.children(&mut cursor)
            .find(|child| matches!(child.kind(), "start_tag" | "self_closing_tag"))
    };

    tag.and_then(|tag| tag.child_by_field_name("name"))
        .is_some_and(|name| svg_lint::resolves_to_svg_namespace(source, name))
}

#[allow(clippy::too_many_arguments)]
fn completion_from_context(
    source: &[u8],
    tree: &tree_sitter::Tree,
    node: tree_sitter::Node<'_>,
    profile: svg_data::SpecSnapshotId,
    // Additive restriction for an edition target outside the four curated
    // snapshots: completion lists are filtered to names the edition's
    // spec-faithful inventory declares. `None` for snapshot/native targets keeps
    // the curated catalog's behavior unchanged.
    inventory: Option<&svg_data::inventory::Inventory>,
    // SVG Native reductive constraints, when the target is the SVG Native
    // profile: completion lists drop constructs the profile does not support.
    // `None` for snapshot/edition targets.
    native: Option<&svg_data::profile::SvgNative>,
    runtime: Option<&RuntimeCompat>,
) -> Option<CompletionResponse> {
    let mut cursor = node;
    loop {
        let kind = cursor.kind();

        if kind.ends_with("_attribute_value") || kind == "quoted_attribute_value" {
            if let Some(attr_wrapper) = attribute_wrapper_ancestor(cursor)
                && attr_wrapper
                    .parent()
                    .is_some_and(|tag| tag_resolves_to_svg(tag, source))
                && let Some(attr_name) = first_attribute_name_text(attr_wrapper, source)
            {
                let items = value_completions(&attr_name, source, tree, cursor, profile);
                if let Some(response) = completion_response(items) {
                    return Some(response);
                }
            }
            return None;
        }

        if kind == "start_tag" || kind == "self_closing_tag" {
            if !tag_resolves_to_svg(cursor, source) {
                return None;
            }
            let elem_name = tag_element_name(cursor, source).unwrap_or("");
            let existing = existing_attribute_names(cursor, source);
            let mut items = attribute_completion_items(elem_name, &existing, profile);
            completion::reconcile_compat_items(&mut items, Some(elem_name), profile, runtime);
            if let Some(inventory) = inventory {
                restrict_attribute_items_to_inventory(&mut items, inventory, elem_name);
            }
            if let Some(native) = native {
                restrict_attribute_items_to_native(&mut items, native, elem_name);
            }
            return completion_response(items);
        }

        if kind == "element" || kind == "svg_root_element" {
            if !tag_resolves_to_svg(cursor, source) {
                return None;
            }
            let elem_name = enclosing_element_name(cursor, source).unwrap_or("");
            svg_data::element(elem_name)?;
            let mut items = child_element_completion_items(elem_name, profile);
            completion::reconcile_compat_items(&mut items, None, profile, runtime);
            if let Some(inventory) = inventory {
                restrict_child_items_to_inventory(&mut items, inventory);
            }
            if let Some(native) = native {
                restrict_element_items_to_native(&mut items, native);
            }
            return completion_response(items);
        }

        if kind == "document" {
            let mut items = root_element_completion_items(profile);
            completion::reconcile_compat_items(&mut items, None, profile, runtime);
            if let Some(native) = native {
                restrict_element_items_to_native(&mut items, native);
            }
            return completion_response(items);
        }

        cursor = cursor.parent()?;
    }
}

struct ClassHoverContext {
    target: String,
    definitions: Vec<ClassDefinitionHover>,
    stylesheet_hrefs: Vec<String>,
}

struct PropertyHoverContext {
    target: String,
    definitions: Vec<CustomPropertyDefinitionHover>,
    stylesheet_hrefs: Vec<String>,
}

struct HoverContext {
    element_markdown: Option<String>,
    attribute_markdown: Option<String>,
    path_attribute: Option<std::ops::Range<usize>>,
    path_preview: PathPreview,
    class_hover: ClassHoverContext,
    property_hover: PropertyHoverContext,
}

const fn empty_class_hover_context() -> ClassHoverContext {
    ClassHoverContext {
        target: String::new(),
        definitions: Vec::new(),
        stylesheet_hrefs: Vec::new(),
    }
}

const fn empty_property_hover_context() -> PropertyHoverContext {
    PropertyHoverContext {
        target: String::new(),
        definitions: Vec::new(),
        stylesheet_hrefs: Vec::new(),
    }
}

fn build_hover_context(
    uri: &Uri,
    pos: Position,
    doc: &DocumentState,
    profile: svg_data::SpecSnapshotId,
    runtime_compat: Option<&RuntimeCompat>,
    native: Option<&'static svg_data::profile::SvgNative>,
    settings: &HoverSettings,
) -> HoverContext {
    let source = doc.source.as_bytes();
    let byte_offset = byte_offset_for_position(source, pos);
    let raw_node = deepest_node_at(&doc.tree, byte_offset);
    let node = if raw_node.is_named() {
        raw_node
    } else {
        raw_node.parent().unwrap_or(raw_node)
    };
    let node_text = node.utf8_text(source).unwrap_or("").to_owned();

    let element_markdown = build_element_hover_markdown(
        node,
        &node_text,
        source,
        profile,
        runtime_compat,
        native,
        settings,
    );
    let attribute_markdown = build_attribute_hover_markdown(
        node,
        &node_text,
        source,
        profile,
        runtime_compat,
        native,
        settings,
    );
    let path_attribute = path_attribute_range(node, source, profile, settings);

    let definition_target = svg_references::definition_target_at(source, &doc.tree, byte_offset);
    let stylesheet_hrefs = svg_references::extract_stylesheet_hrefs(source, &doc.tree);
    let inline_stylesheets = svg_references::collect_inline_stylesheets(source, &doc.tree);

    let (class_hover, property_hover) = match &definition_target {
        Some(svg_references::DefinitionTarget::Class(target_class)) => (
            ClassHoverContext {
                target: target_class.clone(),
                definitions: inline_stylesheets
                    .iter()
                    .flat_map(|stylesheet| {
                        svg_references::collect_class_definitions_from_stylesheet(
                            &stylesheet.css,
                            stylesheet.start_row,
                            stylesheet.start_col,
                        )
                    })
                    .filter(|definition| definition.name == *target_class)
                    .map(|definition| {
                        ClassDefinitionHover::new(uri.clone(), doc.source.clone(), definition)
                    })
                    .collect(),
                stylesheet_hrefs,
            },
            empty_property_hover_context(),
        ),
        Some(svg_references::DefinitionTarget::CustomProperty(target_property)) => (
            empty_class_hover_context(),
            PropertyHoverContext {
                target: target_property.clone(),
                definitions: inline_stylesheets
                    .iter()
                    .flat_map(|stylesheet| {
                        svg_references::collect_custom_property_definitions_from_stylesheet(
                            &stylesheet.css,
                            stylesheet.start_row,
                            stylesheet.start_col,
                        )
                    })
                    .filter(|definition| definition.name == *target_property)
                    .map(|definition| {
                        CustomPropertyDefinitionHover::new(
                            uri.clone(),
                            doc.source.clone(),
                            definition,
                        )
                    })
                    .collect(),
                stylesheet_hrefs,
            },
        ),
        _ => (empty_class_hover_context(), empty_property_hover_context()),
    };

    HoverContext {
        element_markdown,
        attribute_markdown,
        path_attribute,
        path_preview: settings.path_preview,
        class_hover,
        property_hover,
    }
}

/// Select path data when the cursor is anywhere in a `d`/`path` attribute,
/// whether on the attribute name or inside its value.
///
/// The host grammar keys `d_attribute` off the attribute spelling alone, so the
/// owner element still has to resolve to the SVG namespace — a `d` on foreign
/// markup inside `<foreignObject>` belongs to that language's tooling.
fn path_attribute_range(
    node: tree_sitter::Node<'_>,
    source: &[u8],
    profile: svg_data::SpecSnapshotId,
    settings: &HoverSettings,
) -> Option<std::ops::Range<usize>> {
    if !settings.shows(Section::PathSketch) || settings.path_preview == PathPreview::Off {
        return None;
    }
    let element_name = attribute_owner_element_name(node, source)?;
    let attribute = find_ancestor_any(node, &["d_attribute"])?;
    // The grammar keys `d_attribute` off the spelling alone, so `d` on a shape
    // that has no path data, or `path` outside `animateMotion`, would otherwise
    // be sketched as if it drew something. Sketch only where the active profile
    // says the attribute applies to this element.
    let attribute_name = svg_path_preview::attribute_name(attribute, source)?;
    if !svg_data::attributes_for_with_profile(profile, &element_name)
        .iter()
        .any(|applicable| applicable.name == attribute_name)
    {
        return None;
    }
    Some(attribute.byte_range())
}

fn build_element_hover_markdown(
    node: tree_sitter::Node<'_>,
    node_text: &str,
    source: &[u8],
    profile: svg_data::SpecSnapshotId,
    runtime_compat: Option<&RuntimeCompat>,
    native: Option<&'static svg_data::profile::SvgNative>,
    settings: &HoverSettings,
) -> Option<String> {
    if node.kind() != "name" || !svg_lint::resolves_to_svg_namespace(source, node) {
        return None;
    }

    node.parent()
        .filter(|parent| matches!(parent.kind(), "start_tag" | "self_closing_tag" | "end_tag"))
        .and_then(|_| {
            let lookup = svg_data::element_for_profile(profile, node_text);
            let profile_lifecycle = profile_lifecycle_hover_line(profile, &lookup);
            let runtime_override =
                runtime_compat.and_then(|runtime| runtime.elements.get(node_text));

            match lookup {
                svg_data::ProfileLookup::Present { value, .. } => {
                    Some(format_element_hover_with_profile(
                        value,
                        profile,
                        profile_lifecycle,
                        runtime_override,
                        native,
                        settings,
                    ))
                }
                svg_data::ProfileLookup::UnsupportedInProfile { .. } => {
                    svg_data::element(node_text).map(|element| {
                        format_element_hover_with_profile(
                            element,
                            profile,
                            profile_lifecycle,
                            runtime_override,
                            native,
                            settings,
                        )
                    })
                }
                svg_data::ProfileLookup::Unknown => None,
            }
        })
}

fn build_attribute_hover_markdown(
    node: tree_sitter::Node<'_>,
    node_text: &str,
    source: &[u8],
    profile: svg_data::SpecSnapshotId,
    runtime_compat: Option<&RuntimeCompat>,
    native: Option<&'static svg_data::profile::SvgNative>,
    settings: &HoverSettings,
) -> Option<String> {
    let element_name = attribute_owner_element_name(node, source)?;
    let kind = node.kind();
    if !is_attribute_name_kind(kind) {
        return None;
    }

    let lookup =
        svg_data::attribute_for_profile_on_element(profile, node_text, Some(&element_name));
    let profile_lifecycle = profile_lifecycle_hover_line(profile, &lookup);
    let runtime_override =
        runtime_compat.and_then(|runtime| runtime.attribute(node_text, Some(&element_name)));

    match lookup {
        svg_data::ProfileLookup::Present { value, .. } => {
            Some(format_attribute_hover_with_profile_name(
                value,
                node_text,
                crate::hover::AttributeHoverContext {
                    element_name: Some(&element_name),
                    profile,
                    profile_lifecycle,
                    rt: runtime_override,
                    native,
                    settings,
                },
            ))
        }
        svg_data::ProfileLookup::UnsupportedInProfile { known_in } => {
            svg_data::attribute(node_text).map(|attribute| {
                format_unsupported_attribute_hover_with_profile_name(
                    attribute,
                    node_text,
                    Some(&element_name),
                    UnsupportedAttributeHoverProfile {
                        profile,
                        known_in,
                        profile_lifecycle,
                        rt: runtime_override,
                        native,
                        settings,
                    },
                )
            })
        }
        svg_data::ProfileLookup::Unknown => external_attribute_hover(kind, node_text),
    }
}

fn attribute_owner_element_name(node: tree_sitter::Node<'_>, source: &[u8]) -> Option<String> {
    let tag = find_ancestor_any(node, &["start_tag", "self_closing_tag"])?;
    if !tag_resolves_to_svg(tag, source) {
        return None;
    }
    let mut cursor = tag.walk();
    tag.children(&mut cursor)
        .find(|child| child.kind() == "name")
        .and_then(|name| name.utf8_text(source).ok())
        .map(|name| {
            name.split_once(':')
                .map_or(name, |(_, local)| local)
                .to_owned()
        })
}

#[derive(Clone)]
struct SvgLanguageServer {
    client: Client,
    documents: Arc<RwLock<HashMap<Uri, Arc<DocumentState>>>>,
    parser: Arc<RwLock<tree_sitter::Parser>>,
    color_kinds: ColorKindCache,
    stylesheet_cache: StylesheetCache,
    runtime_compat: Arc<RwLock<Option<RuntimeCompat>>>,
    profile_config: Arc<RwLock<ProfileConfig>>,
    hover_settings: Arc<RwLock<HoverSettings>>,
    sketch_scheduler: SketchScheduler,
    markup_support: Arc<RwLock<MarkupSupport>>,
    texts: Arc<StdMutex<HashMap<Uri, (String, i32)>>>,
    pulls_configuration: Arc<AtomicBool>,
    line_folding_only: Arc<AtomicBool>,
    hierarchical_symbols: Arc<AtomicBool>,
    compat_awaits_configuration: Arc<AtomicBool>,
    shutdown_requested: Arc<AtomicBool>,
}

/// Which markup kind the client asked for, per request type.
///
/// LSP has the client list the formats it understands in
/// `textDocument.hover.contentFormat` and
/// `textDocument.completion.completionItem.documentationFormat`, **in order of
/// preference**. A client that lists `["plaintext", "markdown"]` understands
/// both and would rather have plain text, so membership is the wrong question
/// to ask of the list — the first entry the server can produce is.
///
/// A client that lists neither is only promised plain text, so that is what
/// the defaults say: answering Markdown regardless leaves the syntax on
/// screen, while answering plain text to a client that would have rendered
/// Markdown only costs it the formatting.
#[derive(Clone)]
struct MarkupSupport {
    hover: MarkupKind,
    completion: MarkupKind,
}

impl Default for MarkupSupport {
    fn default() -> Self {
        Self {
            hover: MarkupKind::PlainText,
            completion: MarkupKind::PlainText,
        }
    }
}

impl MarkupSupport {
    fn from_capabilities(capabilities: &ClientCapabilities) -> Self {
        let text_document = capabilities.text_document.as_ref();
        let hover = preferred_markup(
            text_document
                .and_then(|document| document.hover.as_ref())
                .and_then(|hover| hover.content_format.as_deref()),
        );
        let completion = preferred_markup(
            text_document
                .and_then(|document| document.completion.as_ref())
                .and_then(|completion| completion.completion_item.as_ref())
                .and_then(|item| item.documentation_format.as_deref()),
        );
        Self { hover, completion }
    }
}

/// The first advertised format this server can produce, or plain text when the
/// client advertised nothing it can.
fn preferred_markup(advertised: Option<&[MarkupKind]>) -> MarkupKind {
    advertised
        .and_then(|formats| {
            formats
                .iter()
                .find(|format| matches!(format, MarkupKind::Markdown | MarkupKind::PlainText))
                .cloned()
        })
        .unwrap_or(MarkupKind::PlainText)
}

impl SvgLanguageServer {
    fn new(client: Client, shutdown_requested: Arc<AtomicBool>) -> Self {
        let mut parser = tree_sitter::Parser::new();
        if parser
            .set_language(&tree_sitter_svg::LANGUAGE.into())
            .is_err()
        {
            panic!("failed to load tree-sitter SVG grammar");
        }
        Self {
            client,
            documents: Arc::new(RwLock::new(HashMap::new())),
            parser: Arc::new(RwLock::new(parser)),
            color_kinds: Arc::new(RwLock::new(HashMap::new())),
            stylesheet_cache: Arc::new(StdRwLock::new(HashMap::new())),
            runtime_compat: Arc::new(RwLock::new(None)),
            profile_config: Arc::new(RwLock::new(ProfileConfig::default())),
            hover_settings: Arc::new(RwLock::new(HoverSettings::default())),
            sketch_scheduler: SketchScheduler::default(),
            markup_support: Arc::new(RwLock::new(MarkupSupport::default())),
            texts: Arc::new(StdMutex::new(HashMap::new())),
            pulls_configuration: Arc::new(AtomicBool::new(false)),
            line_folding_only: Arc::new(AtomicBool::new(false)),
            hierarchical_symbols: Arc::new(AtomicBool::new(false)),
            compat_awaits_configuration: Arc::new(AtomicBool::new(false)),
            shutdown_requested,
        }
    }

    fn open_text(&self, uri: &Uri, text: &str, version: i32) {
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(uri.clone(), (text.to_owned(), version));
    }

    fn change_text(
        &self,
        uri: &Uri,
        changes: &[TextDocumentContentChangeEvent],
        version: i32,
    ) -> Option<String> {
        let mut texts = self
            .texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (text, current) = texts.get_mut(uri)?;
        apply_content_changes(text, changes);
        *current = version;
        let snapshot = text.clone();
        drop(texts);
        Some(snapshot)
    }

    fn newer_text(&self, uri: &Uri, parsed: Option<i32>) -> Option<(String, i32)> {
        let texts = self
            .texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let newer = texts
            .get(uri)
            .filter(|(_, version)| parsed != Some(*version))
            .map(|(text, version)| (text.clone(), *version));
        drop(texts);
        newer
    }

    fn is_open(&self, uri: &Uri) -> bool {
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(uri)
    }

    fn forget_text(&self, uri: &Uri) {
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(uri);
    }

    async fn pull_configuration(&self) -> Option<Value> {
        if !self.pulls_configuration.load(Ordering::Acquire) {
            return None;
        }
        let item = ConfigurationItem {
            scope_uri: None,
            section: Some("svg".to_owned()),
        };
        match self.client.configuration(vec![item]).await {
            Ok(values) => {
                let value = values.into_iter().next()?;
                let section = if value.is_null() {
                    serde_json::json!({})
                } else {
                    value
                };
                let config = serde_json::json!({ "svg": section });
                self.apply_profile_config(&config).await;
                Some(config)
            }
            Err(error) => {
                tracing::warn!(%error, "workspace/configuration request failed");
                None
            }
        }
    }

    async fn start_runtime_compat(&self, enabled: bool) {
        if !enabled {
            *self.runtime_compat.write().await = Some(RuntimeCompat::disabled());
            tracing::info!("runtime compat refresh disabled via svg.runtime_compat=false");
            return;
        }
        let compat = self.runtime_compat.clone();
        let server = self.clone();
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(fetch_runtime_compat).await;
            match result {
                Ok(data) => {
                    let el_count = data.elements.len();
                    let attr_count = data.attributes.len();
                    *compat.write().await = Some(data);
                    tracing::info!(
                        elements = el_count,
                        attributes = attr_count,
                        "runtime compat resolution complete"
                    );
                    server.relint_open_documents().await;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "runtime compat fetch failed");
                }
            }
        });
    }

    async fn document_state(&self, uri: &Uri) -> Option<Arc<DocumentState>> {
        let current = self.documents.read().await.get(uri).cloned();
        let Some((source, version)) = self.newer_text(uri, current.as_ref().map(|doc| doc.version))
        else {
            return current;
        };
        let tree = self.parser.write().await.parse(source.as_bytes(), None);
        let Some(tree) = tree else {
            return current;
        };
        let state = Arc::new(DocumentState {
            sketches: SketchCache::default(),
            version,
            source,
            tree,
        });
        let mut documents = self.documents.write().await;
        if self.is_open(uri)
            && documents
                .get(uri)
                .is_none_or(|stored| stored.version < version)
        {
            documents.insert(uri.clone(), Arc::clone(&state));
        }
        drop(documents);
        Some(state)
    }

    async fn current_lint_inputs_for(
        &self,
        doc: &DocumentState,
    ) -> (
        svg_lint::LintOptions,
        Option<svg_lint::LintOverrides>,
        Option<svg_lint::VerdictOverrides>,
    ) {
        let profile = self.profile_config.read().await;
        let lint_overrides;
        let verdict_overrides;
        {
            let runtime = self.runtime_compat.read().await;
            lint_overrides = runtime.as_ref().map(RuntimeCompat::to_lint_overrides);
            verdict_overrides = runtime.as_ref().map(RuntimeCompat::to_verdict_overrides);
        }
        (
            profile.lint_options_for(doc),
            lint_overrides,
            verdict_overrides,
        )
    }

    async fn relint_open_documents(&self) {
        let profile_config = self.profile_config.read().await.clone();
        let (overrides, verdict_overrides) = {
            let runtime = self.runtime_compat.read().await;
            (
                runtime.as_ref().map(RuntimeCompat::to_lint_overrides),
                runtime.as_ref().map(RuntimeCompat::to_verdict_overrides),
            )
        };
        let snapshot: Vec<_> = {
            let docs = self.documents.read().await;
            docs.iter()
                .map(|(uri, doc)| (uri.clone(), doc.clone()))
                .collect()
        };

        for (uri, doc) in snapshot {
            let source_bytes = doc.source.as_bytes();
            let lint_options = profile_config.lint_options_for(&doc);
            let lint_diags = svg_lint::lint_tree_with_compat(
                source_bytes,
                &doc.tree,
                lint_options,
                overrides.as_ref(),
                verdict_overrides.as_ref(),
            );
            // A document can change after this check and before publish. That
            // brief stale-diagnostics window is acceptable here; holding the
            // read lock through publish would be worse than eventual consistency.
            let is_current = {
                let docs = self.documents.read().await;
                docs.get(&uri).is_some_and(|current| {
                    current.version == doc.version && current.source == doc.source
                })
            };
            if is_current {
                publish_lint_diagnostics(
                    &self.client,
                    uri,
                    source_bytes,
                    lint_diags,
                    Some(doc.version),
                )
                .await;
            }
        }
    }

    async fn path_preview_for(
        &self,
        doc: &Arc<DocumentState>,
        range: Option<std::ops::Range<usize>>,
        svg: bool,
    ) -> Option<String> {
        let range = range?;
        let captured = Arc::clone(doc);
        self.sketch_scheduler
            .get_or_compute(&doc.sketches, range.start, move || {
                let attribute = captured
                    .tree
                    .root_node()
                    .named_descendant_for_byte_range(range.start, range.end)?;
                svg_path_preview::sketch_for_attribute(attribute, captured.source.as_bytes())
            })
            .await
            .map(|sketch| format_path_preview(&sketch, svg))
    }

    async fn hover_context_for(
        &self,
        uri: &Uri,
        pos: Position,
        doc: &DocumentState,
    ) -> HoverContext {
        let (profile, native) = {
            let config = self.profile_config.read().await;
            (
                config.effective_profile_for(doc),
                config.native_constraints(),
            )
        };
        let runtime = self.runtime_compat.read().await;
        let settings = self.hover_settings.read().await;
        build_hover_context(uri, pos, doc, profile, runtime.as_ref(), native, &settings)
    }

    async fn apply_profile_config(&self, config: &Value) {
        match HoverSettings::from_config(config) {
            Ok(settings) => *self.hover_settings.write().await = settings,
            Err(error) => {
                self.client
                    .show_message(
                        MessageType::WARNING,
                        format!("Invalid svg.hover settings; keeping previous settings: {error}"),
                    )
                    .await;
            }
        }
        let (resolved, warning) = resolve_profile_config(config);
        tracing::debug!(
            target = describe_target(&resolved.target),
            resolved_profile = resolved.resolved().as_str(),
            constrained = resolved.is_constrained(),
            "applied SVG profile config"
        );
        *self.profile_config.write().await = resolved;

        if let Some(message) = warning {
            self.client.log_message(MessageType::WARNING, message).await;
        }
    }

    /// Parse source, run linter, publish diagnostics, store document state.
    async fn update_document(&self, uri: Uri, source: String, version: i32) {
        let tree = {
            let mut parser = self.parser.write().await;
            parser.parse(source.as_bytes(), None)
        };

        let Some(tree) = tree else {
            tracing::warn!(uri = ?uri, "tree-sitter parse returned None; document state not updated");
            return;
        };

        let state = Arc::new(DocumentState {
            sketches: SketchCache::default(),
            version,
            source,
            tree,
        });
        let source_bytes = state.source.as_bytes();
        let (lint_options, overrides, verdict_overrides) =
            self.current_lint_inputs_for(&state).await;
        let lint_diags = svg_lint::lint_tree_with_compat(
            source_bytes,
            &state.tree,
            lint_options,
            overrides.as_ref(),
            verdict_overrides.as_ref(),
        );
        {
            let mut documents = self.documents.write().await;
            if !self.is_open(&uri) {
                return;
            }
            if documents
                .get(&uri)
                .is_some_and(|current| current.version > version)
            {
                tracing::debug!(uri = ?uri, version, "dropping a parse older than the stored document");
                return;
            }
            documents.insert(uri.clone(), state.clone());
        }
        self.color_kinds
            .write()
            .await
            .retain(|key, _| key.uri != uri);

        publish_lint_diagnostics(&self.client, uri, source_bytes, lint_diags, Some(version)).await;
    }

    async fn hover_contents(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;

        let Some(doc) = self.document_state(uri).await else {
            return Ok(None);
        };
        let HoverContext {
            element_markdown,
            attribute_markdown,
            path_attribute,
            path_preview,
            class_hover,
            property_hover,
        } = self.hover_context_for(uri, pos, &doc).await;
        let kind = self.markup_support.read().await.hover.clone();

        if let Some(markdown) = element_markdown {
            return Ok(Some(hover_in(kind, markdown)));
        }

        let svg = path_preview == PathPreview::Svg && kind == MarkupKind::Markdown;
        let path_sketch = self.path_preview_for(&doc, path_attribute, svg).await;
        match (path_sketch, attribute_markdown) {
            (Some(sketch), Some(markdown)) => {
                let markdown = format!("{sketch}\n\n---\n\n{markdown}");
                return Ok(Some(hover_in(kind, markdown)));
            }
            (Some(markdown), None) | (None, Some(markdown)) => {
                return Ok(Some(hover_in(kind, markdown)));
            }
            (None, None) => {}
        }

        let ClassHoverContext {
            target: target_class,
            mut definitions,
            stylesheet_hrefs,
        } = class_hover;
        if !target_class.is_empty() {
            let mut local_definitions = Vec::new();
            let mut remote_definitions = Vec::new();

            for href in stylesheet_hrefs {
                let Some((stylesheet, is_remote)) =
                    resolve_external_stylesheet_off_thread(&self.stylesheet_cache, uri, href).await
                else {
                    continue;
                };

                let defs = class_definition_hovers_from_stylesheet(
                    &stylesheet.uri,
                    &stylesheet.source,
                    &target_class,
                );

                if is_remote {
                    remote_definitions.extend(defs);
                } else {
                    local_definitions.extend(defs);
                }
            }

            definitions.extend(local_definitions);
            definitions.extend(remote_definitions);

            if !definitions.is_empty() {
                return Ok(Some(hover_in(
                    kind,
                    format_class_hover(&target_class, &definitions),
                )));
            }
        }

        let PropertyHoverContext {
            target: target_property,
            mut definitions,
            stylesheet_hrefs,
        } = property_hover;
        if !target_property.is_empty() {
            let mut local_definitions = Vec::new();
            let mut remote_definitions = Vec::new();

            for href in stylesheet_hrefs {
                let Some((stylesheet, is_remote)) =
                    resolve_external_stylesheet_off_thread(&self.stylesheet_cache, uri, href).await
                else {
                    continue;
                };

                let defs = custom_property_definition_hovers_from_stylesheet(
                    &stylesheet.uri,
                    &stylesheet.source,
                    &target_property,
                );

                if is_remote {
                    remote_definitions.extend(defs);
                } else {
                    local_definitions.extend(defs);
                }
            }

            definitions.extend(local_definitions);
            definitions.extend(remote_definitions);

            if !definitions.is_empty() {
                return Ok(Some(hover_in(
                    kind,
                    format_custom_property_hover(&target_property, &definitions),
                )));
            }
        }

        Ok(None)
    }

    async fn format_edits(
        &self,
        uri: &Uri,
        options: &FormattingOptions,
        within: Option<Range>,
    ) -> Option<Vec<TextEdit>> {
        let doc = self.document_state(uri).await?;
        let format_options = svg_format::FormatOptions {
            indent_width: usize::try_from(options.tab_size).unwrap_or(usize::MAX),
            insert_spaces: options.insert_spaces,
            ..Default::default()
        };
        let formatted = formatting::apply_whitespace_options(
            svg_format::format_with_options(&doc.source, format_options),
            options,
        );
        let within = within.map(|range| formatting::expand_to_tags(&doc.tree, range));
        Some(formatting::text_edits(&doc.source, &formatted, within))
    }

    async fn copy_svg_as_data_uri(&self, uri: &Uri) -> std::result::Result<(), String> {
        let cached = self.document_state(uri).await.map(|doc| doc.source.clone());
        let source = if let Some(s) = cached {
            s
        } else {
            let url = Url::parse(uri.as_str())
                .map_err(|err| format!("Invalid URI {}: {err}", uri.as_str()))?;
            let path = url
                .to_file_path()
                .map_err(|()| format!("Cannot resolve file path for {}", uri.as_str()))?;
            tokio::fs::read_to_string(&path)
                .await
                .map_err(|err| format!("Failed to read {}: {err}", path.display()))?
        };

        let data_uri = svg_data_uri(&source);
        tokio::task::spawn_blocking(move || copy_text_to_system_clipboard(&data_uri))
            .await
            .map_err(|err| format!("Clipboard task failed: {err}"))?
    }
}

impl LanguageServer for SvgLanguageServer {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        tracing::info!("initialize");

        // Record what the client said it can render before answering anything.
        // This is the only point LSP offers it, and every hover and completion
        // afterwards is shaped by it.
        *self.markup_support.write().await = MarkupSupport::from_capabilities(&params.capabilities);
        let pulls_configuration = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.configuration)
            .unwrap_or(false);
        self.pulls_configuration
            .store(pulls_configuration, Ordering::Release);
        let line_folding_only = params
            .capabilities
            .text_document
            .as_ref()
            .and_then(|document| document.folding_range.as_ref())
            .and_then(|folding| folding.line_folding_only)
            .unwrap_or(false);
        self.line_folding_only
            .store(line_folding_only, Ordering::Release);
        let hierarchical_symbols = params
            .capabilities
            .text_document
            .as_ref()
            .and_then(|document| document.document_symbol.as_ref())
            .and_then(|symbols| symbols.hierarchical_document_symbol_support)
            .unwrap_or(false);
        self.hierarchical_symbols
            .store(hierarchical_symbols, Ordering::Release);

        let drift_check_enabled = params
            .initialization_options
            .as_ref()
            .is_some_and(configured_drift_check);

        let runtime_compat = params
            .initialization_options
            .as_ref()
            .and_then(configured_runtime_compat);

        if let Some(config) = params.initialization_options.as_ref() {
            self.apply_profile_config(config).await;
        }

        // Opt-in background svgwg-drift probe: warn once if the baked spec
        // catalog has drifted from live W3C / svgwg. Best-effort and silent when
        // offline or up to date (see `svgwg_drift`).
        if drift_check_enabled {
            let server = self.clone();
            tokio::spawn(async move {
                match tokio::task::spawn_blocking(svgwg_drift::fetch_report).await {
                    Ok(Some(report)) if report.is_stale() => {
                        server
                            .client
                            .show_message(MessageType::WARNING, report.message())
                            .await;
                    }
                    Ok(_) => tracing::info!("svgwg drift: up to date or undetermined"),
                    Err(error) => tracing::warn!(%error, "svgwg drift task panicked"),
                }
            });
        }

        if runtime_compat.is_none() && pulls_configuration {
            self.compat_awaits_configuration
                .store(true, Ordering::Release);
        } else {
            self.start_runtime_compat(runtime_compat.unwrap_or(true))
                .await;
        }

        Ok(InitializeResult {
            capabilities: server_capabilities(),
            server_info: Some(ServerInfo {
                name: env!("CARGO_PKG_NAME").to_owned(),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            }),
            ..Default::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        let pulled = self.pull_configuration().await;
        if self
            .compat_awaits_configuration
            .swap(false, Ordering::AcqRel)
        {
            self.start_runtime_compat(
                pulled
                    .as_ref()
                    .and_then(configured_runtime_compat)
                    .unwrap_or(true),
            )
            .await;
        }
        if pulled.is_some() {
            self.relint_open_documents().await;
        }
    }

    // Nothing to await on shutdown, so return a ready future directly rather
    // than an `async fn` with no `.await` (which the trait allows via RPITIT).
    fn shutdown(&self) -> impl std::future::Future<Output = Result<()>> + Send {
        tracing::info!("shutdown requested");
        self.shutdown_requested.store(true, Ordering::Release);
        std::future::ready(Ok(()))
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        tracing::debug!(uri = ?params.text_document.uri, "did_open");
        let document = params.text_document;
        self.open_text(&document.uri, &document.text, document.version);
        self.update_document(document.uri, document.text, document.version)
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        tracing::debug!(uri = ?params.text_document.uri, "did_change");
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        // tower-lsp-server keeps arrival order only until each handler's first await.
        let Some(text) = self.change_text(&uri, &params.content_changes, version) else {
            tracing::warn!(uri = ?uri, "did_change for a document that is not open");
            return;
        };
        self.update_document(uri, text, version).await;
    }

    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        tracing::debug!("did_change_configuration");
        let pushed = params.settings.get("svg").is_some()
            || (params.settings.is_object() && !self.pulls_configuration.load(Ordering::Acquire));
        let applied = if pushed {
            self.apply_profile_config(&params.settings).await;
            true
        } else {
            self.pull_configuration().await.is_some()
        };
        if applied {
            self.relint_open_documents().await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        tracing::debug!(uri = ?params.text_document.uri, "did_close");
        self.forget_text(&params.text_document.uri);
        self.documents
            .write()
            .await
            .remove(&params.text_document.uri);
        self.color_kinds
            .write()
            .await
            .retain(|key, _| key.uri != params.text_document.uri);
        self.client
            .publish_diagnostics(params.text_document.uri, vec![], None)
            .await;
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        Ok(self
            .format_edits(&params.text_document.uri, &params.options, None)
            .await)
    }

    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        Ok(self
            .format_edits(
                &params.text_document.uri,
                &params.options,
                Some(params.range),
            )
            .await)
    }

    async fn document_color(&self, params: DocumentColorParams) -> Result<Vec<ColorInformation>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(Vec::new());
        };
        let source_bytes = doc.source.as_bytes();
        let entries = svg_color::extract_colors_from_tree(source_bytes, &doc.tree)
            .into_iter()
            .map(|color| {
                let start_char = byte_col_to_utf16(source_bytes, color.start_row, color.start_col);
                let end_char = byte_col_to_utf16(source_bytes, color.end_row, color.end_col);
                let key = ColorPositionKey {
                    uri: params.text_document.uri.clone(),
                    line: u32_from_usize(color.start_row),
                    character_utf16: start_char,
                };
                let info = ColorInformation {
                    range: Range::new(
                        Position::new(u32_from_usize(color.start_row), start_char),
                        Position::new(u32_from_usize(color.end_row), end_char),
                    ),
                    color: Color {
                        red: color.r,
                        green: color.g,
                        blue: color.b,
                        alpha: color.a,
                    },
                };
                (info, key, color.kind)
            })
            .collect::<Vec<_>>();
        let uri = params.text_document.uri.clone();

        let result = entries.iter().map(|(info, _, _)| info.clone()).collect();

        {
            let mut kinds = self.color_kinds.write().await;
            // Clear stale entries for this URI
            kinds.retain(|key, _| key.uri != uri);
            for (_, key, kind) in entries {
                kinds.insert(key, kind);
            }
        }

        Ok(result)
    }

    async fn color_presentation(
        &self,
        params: ColorPresentationParams,
    ) -> Result<Vec<ColorPresentation>> {
        let key = ColorPositionKey {
            uri: params.text_document.uri,
            line: params.range.start.line,
            character_utf16: params.range.start.character,
        };
        let kind = self
            .color_kinds
            .read()
            .await
            .get(&key)
            .copied()
            .unwrap_or(svg_color::ColorKind::Hex);

        let labels = svg_color::color_presentations(
            params.color.red,
            params.color.green,
            params.color.blue,
            params.color.alpha,
            kind,
        );

        let result = labels
            .into_iter()
            .map(|label| ColorPresentation {
                text_edit: Some(TextEdit::new(params.range, label.clone())),
                label,
                additional_text_edits: None,
            })
            .collect();

        Ok(result)
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        let pos = params.text_document_position_params.position;
        let Some(mut hover) = self.hover_contents(params).await? else {
            return Ok(None);
        };
        if hover.range.is_none()
            && let Some(doc) = self.document_state(&uri).await
        {
            hover.range = token_range(&doc, pos);
        }
        Ok(Some(hover))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        let nested = symbols::document_symbols(&doc.source, &doc.tree);
        Ok(Some(if self.hierarchical_symbols.load(Ordering::Acquire) {
            DocumentSymbolResponse::Nested(nested)
        } else {
            DocumentSymbolResponse::Flat(symbols::flat_symbols(nested, &params.text_document.uri))
        }))
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let uri = params.text_document_position.text_document.uri;
        let Some(doc) = self.document_state(&uri).await else {
            return Ok(None);
        };
        let ranges = references::references(
            &doc.source,
            &doc.tree,
            params.text_document_position.position,
            params.context.include_declaration,
        );
        Ok(Some(
            ranges
                .into_iter()
                .map(|range| Location::new(uri.clone(), range))
                .collect(),
        ))
    }

    async fn prepare_rename(
        &self,
        params: TextDocumentPositionParams,
    ) -> Result<Option<PrepareRenameResponse>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        Ok(
            rename::prepare_rename(&doc.source, &doc.tree, params.position)
                .map(PrepareRenameResponse::Range),
        )
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let uri = params.text_document_position.text_document.uri;
        let Some(doc) = self.document_state(&uri).await else {
            return Ok(None);
        };
        let edits = rename::rename(
            &doc.source,
            &doc.tree,
            params.text_document_position.position,
            &params.new_name,
        )
        .map_err(RpcError::invalid_params)?;
        Ok(edits.map(|edits| WorkspaceEdit::new(HashMap::from([(uri, edits)]))))
    }

    async fn document_link(&self, params: DocumentLinkParams) -> Result<Option<Vec<DocumentLink>>> {
        let uri = &params.text_document.uri;
        let Some(doc) = self.document_state(uri).await else {
            return Ok(None);
        };
        Ok(Some(links::document_links(&doc.source, &doc.tree, uri)))
    }

    async fn folding_range(&self, params: FoldingRangeParams) -> Result<Option<Vec<FoldingRange>>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        let line_folding_only = self.line_folding_only.load(Ordering::Acquire);
        Ok(Some(folding::folding_ranges(
            &doc.source,
            &doc.tree,
            line_folding_only,
        )))
    }

    async fn selection_range(
        &self,
        params: SelectionRangeParams,
    ) -> Result<Option<Vec<SelectionRange>>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        Ok(Some(selection::selection_ranges(
            &doc.source,
            &doc.tree,
            &params.positions,
        )))
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        Ok(Some(SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data: semantic_tokens::semantic_tokens(&doc.source, &doc.tree),
        })))
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        let Some(doc) = self.document_state(&params.text_document.uri).await else {
            return Ok(None);
        };
        Ok(Some(inlay_hints::inlay_hints(
            &doc.source,
            &doc.tree,
            params.range,
        )))
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let uri = &params.text_document.uri;
        let Some(doc) = self.document_state(uri).await else {
            return Ok(None);
        };

        let mut seen = std::collections::HashSet::new();
        let mut actions = vec![copy_data_uri_code_action(uri)];

        for diagnostic in &params.context.diagnostics {
            let Some(code) = suppression_code(diagnostic) else {
                continue;
            };
            let effective_row =
                effective_suppression_row(doc.source.as_bytes(), &doc.tree, diagnostic);
            let key = (code.to_owned(), effective_row);
            if !seen.insert(key) {
                continue;
            }
            actions.extend(suppression_code_actions_for_diagnostic(
                uri,
                &doc.source,
                diagnostic,
                effective_row,
            ));
        }

        let only = params.context.only.as_deref();
        actions.retain(|action| code_action_requested(action, only));
        Ok(Some(actions))
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<Value>> {
        match params.command.as_str() {
            COPY_DATA_URI_COMMAND => {
                let uri = params
                    .arguments
                    .first()
                    .and_then(Value::as_str)
                    .and_then(|value| value.parse::<Uri>().ok());

                let Some(uri) = uri else {
                    self.client
                        .show_message(
                            MessageType::ERROR,
                            "Copy SVG as data URI requires a document URI.",
                        )
                        .await;
                    return Ok(None);
                };

                match self.copy_svg_as_data_uri(&uri).await {
                    Ok(()) => {
                        self.client
                            .show_message(MessageType::INFO, "Copied SVG as data URI.")
                            .await;
                    }
                    Err(message) => {
                        self.client.show_message(MessageType::ERROR, message).await;
                    }
                }

                Ok(None)
            }
            unknown => Err(RpcError::invalid_params(format!(
                "Unknown command `{unknown}`"
            ))),
        }
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;

        let Some(doc) = self.document_state(uri).await else {
            return Ok(None);
        };
        let Some(DefinitionContext {
            target,
            inline_locations,
            stylesheet_hrefs,
        }) = build_definition_context(uri, pos, &doc)
        else {
            return Ok(None);
        };

        if matches!(target, svg_references::DefinitionTarget::Id(_)) {
            return Ok(definition_response_from_locations(inline_locations));
        }

        let mut locations = inline_locations;
        let mut local_locations = Vec::new();
        let mut remote_locations = Vec::new();

        for href in stylesheet_hrefs {
            let Some((stylesheet, is_remote)) =
                resolve_external_stylesheet_off_thread(&self.stylesheet_cache, uri, href).await
            else {
                continue;
            };

            let defs = stylesheet_definition_locations(&stylesheet, &target);

            if is_remote {
                remote_locations.extend(defs);
            } else {
                local_locations.extend(defs);
            }
        }

        locations.extend(local_locations);
        locations.extend(remote_locations);

        Ok(definition_response_from_locations(locations))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = &params.text_document_position.text_document.uri;
        let pos = params.text_document_position.position;

        let Some(doc) = self.document_state(uri).await else {
            return Ok(None);
        };

        let source = doc.source.as_bytes();
        let byte_offset = byte_offset_for_position(source, pos);
        let node = deepest_node_at(&doc.tree, byte_offset);

        if let Some(items) = closing_tags::completion(source, &doc.tree, byte_offset) {
            return Ok(completion_response(items));
        }

        if is_comment_like_context(node) {
            return Ok(None);
        }

        if let Some(items) = style_completion_items(source, &doc.tree, byte_offset)
            && let Some(response) = completion_response(items)
        {
            return Ok(Some(response));
        }

        if is_embedded_non_svg_context(node, source) {
            return Ok(None);
        }

        let response = {
            let runtime = self.runtime_compat.read().await;
            let profile_config = self.profile_config.read().await;
            completion_from_context(
                source,
                &doc.tree,
                node,
                profile_config.effective_profile_for(&doc),
                profile_config.active_edition_inventory(&doc),
                profile_config.native_constraints(),
                runtime.as_ref(),
            )
        };

        // Completion documentation is written as Markdown wherever it is
        // built, so it is rendered down here rather than at each of those
        // places — one gate for every path that can put documentation on an
        // item, including the ones that only borrow a hover's text.
        let mut response = response;
        if self.markup_support.read().await.completion != MarkupKind::Markdown
            && let Some(response) = response.as_mut()
        {
            for item in completion_items_of(response) {
                plainify_documentation(item);
            }
        }
        Ok(response)
    }
}

/// The items of a completion response, whichever shape the response took.
fn completion_items_of(response: &mut CompletionResponse) -> &mut [CompletionItem] {
    match response {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &mut list.items,
    }
}

/// Render an item's Markdown documentation down to plain text in place.
fn plainify_documentation(item: &mut CompletionItem) {
    let Some(Documentation::MarkupContent(markup)) = item.documentation.as_mut() else {
        return;
    };
    if markup.kind == MarkupKind::Markdown {
        markup.value = hover::to_plain_text(&markup.value);
        markup.kind = MarkupKind::PlainText;
    }
}

/// Run the SVG language server over stdio using the LSP transport.
///
/// # Examples
///
/// ```rust,no_run
/// #[tokio::main]
/// async fn main() -> std::process::ExitCode {
///     svg_language_server::run_stdio_server().await
/// }
/// ```
pub async fn run_stdio_server() -> ExitCode {
    let _logging = init_logging();
    let shutdown_requested = Arc::new(AtomicBool::new(false));
    let flag = shutdown_requested.clone();
    let (service, socket) = LspService::new(move |client| SvgLanguageServer::new(client, flag));
    tracing::info!("starting LSP server");
    transport::serve(tokio::io::stdin(), tokio::io::stdout(), service, socket).await;
    tracing::info!("LSP server exited");
    if shutdown_requested.load(Ordering::Acquire) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {

    #[tokio::test]
    async fn requests_see_text_that_has_not_been_linted_yet() {
        let (service, _socket) =
            LspService::new(|client| SvgLanguageServer::new(client, Arc::default()));
        let server = service.inner();
        let uri: Uri = "file:///pending.svg"
            .parse()
            .unwrap_or_else(|_| unreachable!("valid uri"));
        server.open_text(&uri, "<svg/>", 1);
        server
            .update_document(uri.clone(), "<svg/>".to_owned(), 1)
            .await;
        let edited = server.change_text(
            &uri,
            &[TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text: "<svg><rect/></svg>".to_owned(),
            }],
            2,
        );
        assert_eq!(edited.as_deref(), Some("<svg><rect/></svg>"));
        let state = server.document_state(&uri).await;
        assert_eq!(
            state.as_ref().map(|doc| (doc.version, doc.source.as_str())),
            Some((2, "<svg><rect/></svg>"))
        );
        server
            .update_document(uri.clone(), "<svg/>".to_owned(), 1)
            .await;
        assert_eq!(
            server.document_state(&uri).await.map(|doc| doc.version),
            Some(2)
        );
        server.forget_text(&uri);
        server.documents.write().await.remove(&uri);
        assert!(server.document_state(&uri).await.is_none());
    }

    #[test]
    fn advertised_order_decides_the_markup_kind() {
        use super::{MarkupKind, preferred_markup};
        // Listed in preference order, so the first one the server can produce
        // wins rather than the first one it happens to look for.
        assert_eq!(
            preferred_markup(Some(&[MarkupKind::Markdown, MarkupKind::PlainText])),
            MarkupKind::Markdown
        );
        assert_eq!(
            preferred_markup(Some(&[MarkupKind::PlainText, MarkupKind::Markdown])),
            MarkupKind::PlainText,
            "a client that prefers plain text and merely tolerates markdown should be given plain \
             text"
        );
        assert_eq!(preferred_markup(Some(&[])), MarkupKind::PlainText);
        assert_eq!(preferred_markup(None), MarkupKind::PlainText);
    }
    use tower_lsp_server::ls_types::CodeActionOrCommand;

    use super::*;
    use crate::positions::position_for_byte_offset;

    type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

    fn offset_of(source: &str, needle: &str) -> std::result::Result<usize, &'static str> {
        source.find(needle).ok_or("needle not present")
    }

    fn labeled(label: &str) -> CompletionItem {
        CompletionItem {
            label: label.to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn native_constraints_only_for_svg_native_target() {
        let native_cfg = ProfileConfig {
            target: ConfiguredTarget::SvgNative,
            force: false,
        };
        assert!(native_cfg.native_constraints().is_some());
        assert!(ProfileConfig::default().native_constraints().is_none());
    }

    #[test]
    fn svg_native_restricts_completion_to_supported_constructs() {
        let native = svg_data::profile::svg_native();

        // `clipPath` is recorded unsupported by SVG Native; `g` is not.
        let mut elements = vec![labeled("g"), labeled("clipPath")];
        restrict_element_items_to_native(&mut elements, native);
        let labels: Vec<&str> = elements.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"g"), "supported element kept: {labels:?}");
        assert!(
            !labels.contains(&"clipPath"),
            "unsupported element dropped: {labels:?}"
        );

        // `clip-path` is an unsupported attribute; `fill` is not.
        let mut attributes = vec![labeled("fill"), labeled("clip-path")];
        restrict_attribute_items_to_native(&mut attributes, native, "rect");
        let labels: Vec<&str> = attributes.iter().map(|item| item.label.as_str()).collect();
        assert!(
            labels.contains(&"fill"),
            "supported attribute kept: {labels:?}"
        );
        assert!(
            !labels.contains(&"clip-path"),
            "unsupported attribute dropped: {labels:?}"
        );
    }

    #[test]
    fn ascii_fixture_lengths_match_inline_probes() {
        assert_eq!(r#"<svg><rect height="32" /></svg>"#.len(), 31);
        assert_eq!(r"<svg><script>con</script></svg>".len(), 31);
        assert_eq!(r"<svg><rect></rect></svg>".len(), 24);
        assert_eq!(r#"<svg><use height="32" /></svg>"#.len(), 30);
        assert_eq!(
            r#"<svg><defs><linearGradient id="g1" /></defs><use href="" /></svg>"#.len(),
            65
        );
    }

    #[test]
    fn byte_offsets_match_inline_completion_probes() {
        let cases = [
            (r#"<svg><rect height="32" /></svg>"#, 22u32, 22usize),
            (r#"<svg><use height="32" /></svg>"#, 22u32, 22usize),
            (r"<svg><script>con</script></svg>", 15u32, 15usize),
            (
                r#"<svg><defs><linearGradient id="g1" /></defs><use href="" /></svg>"#,
                55u32,
                55usize,
            ),
        ];

        for (source, character, expected_offset) in cases {
            let position = Position::new(0, character);
            let actual_offset = byte_offset_for_position(source.as_bytes(), position);
            assert_eq!(
                actual_offset, expected_offset,
                "unexpected byte offset for {source:?} at UTF-16 column {character}"
            );
            assert_eq!(
                position_for_byte_offset(source.as_bytes(), expected_offset),
                position,
                "offset round-trip failed for {source:?} at byte {expected_offset}"
            );
        }
    }

    #[test]
    fn multiline_completion_probe_positions_match_inline_checks() -> TestResult {
        let source = r#"<svg>
    <filter id="f1">
        <!-- Place cursor after < here -->
    </filter>
</svg>"#;
        let position = Position::new(2, 33);
        let expected_offset = offset_of(source, "< here")? + 1;

        assert_eq!(
            byte_offset_for_position(source.as_bytes(), position),
            expected_offset,
            "unexpected byte offset for multiline comment completion probe"
        );
        assert_eq!(
            position_for_byte_offset(source.as_bytes(), expected_offset),
            position,
            "multiline comment completion probe should round-trip"
        );
        Ok(())
    }

    #[test]
    fn copy_data_uri_code_action_uses_document_uri() -> TestResult {
        let action = copy_data_uri_code_action(&"file:///test.svg".parse::<Uri>()?);
        let CodeActionOrCommand::CodeAction(action) = action else {
            panic!("expected code action");
        };
        let command = action.command.ok_or("copy action should have a command")?;
        let uri = command
            .arguments
            .ok_or("copy action should have a uri")?
            .into_iter()
            .next()
            .ok_or("copy action should include exactly one uri")?;

        assert_eq!(command.command, COPY_DATA_URI_COMMAND);
        assert_eq!(uri.as_str(), Some("file:///test.svg"));
        Ok(())
    }

    #[test]
    fn goto_definition_target_resolves_paint_server_reference() -> TestResult {
        let source = r#"<svg><rect fill="url(#style-gradient)" /><linearGradient id="style-gradient" /></svg>"#;
        let offset = offset_of(source, "style-gradient)")? + 2;

        assert_eq!(
            svg_references::definition_target_at(
                source.as_bytes(),
                &svg_references_test_tree(source)?,
                offset,
            ),
            Some(svg_references::DefinitionTarget::Id(
                "style-gradient".into()
            ))
        );
        Ok(())
    }

    #[test]
    fn goto_definition_target_does_not_resolve_url_wrapper() -> TestResult {
        let source = r#"<svg><rect fill="url(#style-gradient)" /><linearGradient id="style-gradient" /></svg>"#;
        let offset = offset_of(source, "url(")? + 1;

        assert_eq!(
            svg_references::definition_target_at(
                source.as_bytes(),
                &svg_references_test_tree(source)?,
                offset,
            ),
            None
        );
        Ok(())
    }

    #[test]
    fn collect_id_definitions_matches_id_token() -> TestResult {
        let source = r#"<svg><rect fill="url(#style-gradient)" /><linearGradient id="style-gradient" /></svg>"#;
        let definitions = svg_references::collect_id_definitions(
            source.as_bytes(),
            &svg_references_test_tree(source)?,
        );
        assert!(
            definitions
                .iter()
                .any(|definition| definition.name == "style-gradient")
        );
        Ok(())
    }

    fn svg_references_test_tree(
        source: &str,
    ) -> std::result::Result<tree_sitter::Tree, &'static str> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_svg::LANGUAGE.into())
            .map_err(|_| "SVG grammar")?;
        parser.parse(source, None).ok_or("tree")
    }

    #[test]
    fn config_without_target_defaults_to_snapshot() {
        let (config, warning) = resolve_profile_config(&serde_json::json!({}));
        assert!(matches!(config.target, ConfiguredTarget::Snapshot(_)));
        assert!(!config.is_constrained());
        assert!(config.edition_inventory().is_none());
        assert!(warning.is_none());
    }

    #[test]
    fn config_svg_native_profile_is_constrained_target() {
        let (config, warning) =
            resolve_profile_config(&serde_json::json!({ "svg": { "profile": "svg-native" } }));
        assert!(matches!(config.target, ConfiguredTarget::SvgNative));
        assert!(config.is_constrained());
        // SVG Native bases on the SVG 2 editor's draft.
        assert_eq!(
            config.resolved(),
            svg_data::SpecSnapshotId::Svg2EditorsDraft
        );
        // No edition inventory restriction for a profile target.
        assert!(config.edition_inventory().is_none());
        assert!(warning.is_none());
    }

    #[test]
    fn config_dated_edition_resolves_when_inventory_baked() {
        // The 2016-09-15 SVG 2 CR has a baked inventory but is *not* a curated
        // snapshot, so it must surface an edition inventory restriction.
        let (config, warning) = resolve_profile_config(&serde_json::json!({
            "svg": { "edition": { "series": "svg2", "date": "2016-09-15" } }
        }));
        assert!(matches!(config.target, ConfiguredTarget::Edition(_)));
        assert!(config.edition_inventory().is_some());
        // Any SVG 2 edition bases on the editor's draft for the snapshot pipeline.
        assert_eq!(
            config.resolved(),
            svg_data::SpecSnapshotId::Svg2EditorsDraft
        );
        assert!(warning.is_none());
    }

    #[test]
    fn config_editors_draft_edition_has_no_inventory_restriction() {
        // The editor's-draft edition *is* a curated snapshot, so it imposes no
        // additive inventory restriction even though it parses as an edition.
        let (config, _) = resolve_profile_config(&serde_json::json!({
            "svg": { "edition": { "series": "svg2", "editors_draft": true } }
        }));
        assert!(matches!(config.target, ConfiguredTarget::Edition(_)));
        assert!(config.edition_inventory().is_none());
    }

    #[test]
    fn config_unknown_edition_falls_back_to_profile() {
        // A series/date with no baked inventory is rejected and falls through to
        // the (absent) profile, i.e. the default snapshot.
        let (config, _) = resolve_profile_config(&serde_json::json!({
            "svg": { "edition": { "series": "svg2", "date": "1999-01-01" } }
        }));
        assert!(matches!(config.target, ConfiguredTarget::Snapshot(_)));
    }
}
