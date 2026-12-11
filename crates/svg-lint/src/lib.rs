//! Structural SVG lint rules and suppression handling.
//!
//! This crate validates SVG trees against the generated catalog and returns
//! transport-agnostic diagnostics. A convenience `lint()` entry point handles
//! parsing internally.
//!
//! # Examples
//!
//! ```rust
//! let diagnostics = svg_lint::lint(br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#);
//! assert!(diagnostics.iter().any(|d| d.code == svg_lint::DiagnosticCode::DuplicateId));
//! ```

mod namespaces;
mod rules;
/// Public diagnostic data structures returned by the linter.
pub mod types;
mod values;
mod version;

pub use namespaces::{resolves_to_svg_namespace, tag_chain_resolves_to_svg_namespace};
use tree_sitter::Parser;
pub use types::{
    CompatFlags, DiagnosticCode, LintOptions, LintOverrides, Severity, SvgDiagnostic,
    VerdictOverrides,
};
pub use version::{effective_profile, extract_declared_version};

/// Parse source and lint.
///
/// # Panics
///
/// Panics if the compiled tree-sitter SVG grammar cannot be loaded.
///
/// # Examples
///
/// ```rust
/// let diagnostics = svg_lint::lint(br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#);
/// assert!(diagnostics.iter().any(|diag| diag.code == svg_lint::DiagnosticCode::DuplicateId));
/// ```
#[must_use]
pub fn lint(source: &[u8]) -> Vec<SvgDiagnostic> {
    lint_with_options(source, LintOptions::default())
}

/// Parse source and lint with an explicit profile.
///
/// # Panics
///
/// Panics if the compiled tree-sitter SVG grammar cannot be loaded.
///
/// # Examples
///
/// ```rust
/// let diagnostics = svg_lint::lint_with_options(
///     br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#,
///     svg_lint::LintOptions::default(),
/// );
/// assert!(diagnostics.iter().any(|diag| diag.code == svg_lint::DiagnosticCode::DuplicateId));
/// ```
#[must_use]
pub fn lint_with_options(source: &[u8], options: LintOptions) -> Vec<SvgDiagnostic> {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_svg::LANGUAGE.into())
        .is_err()
    {
        panic!("SVG grammar ABI mismatch: rebuild tree-sitter-svg");
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };
    lint_tree_with_options(source, &tree, options, None)
}

/// Lint an already-parsed tree with optional runtime compat overrides.
///
/// # Examples
///
/// ```rust
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let source = br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#;
/// let mut parser = tree_sitter::Parser::new();
/// parser.set_language(&tree_sitter_svg::LANGUAGE.into())?;
/// let tree = parser.parse(source, None).ok_or("parse failed")?;
/// let diagnostics = svg_lint::lint_tree(source, &tree, None);
/// assert!(diagnostics.iter().any(|diag| diag.code == svg_lint::DiagnosticCode::DuplicateId));
/// # Ok(())
/// # }
/// ```
#[must_use]
pub fn lint_tree(
    source: &[u8],
    tree: &tree_sitter::Tree,
    overrides: Option<&LintOverrides>,
) -> Vec<SvgDiagnostic> {
    lint_tree_with_options(source, tree, LintOptions::default(), overrides)
}

/// Lint an already-parsed tree with explicit profile options.
///
/// # Examples
///
/// ```rust
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let source = br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#;
/// let mut parser = tree_sitter::Parser::new();
/// parser.set_language(&tree_sitter_svg::LANGUAGE.into())?;
/// let tree = parser.parse(source, None).ok_or("parse failed")?;
/// let diagnostics = svg_lint::lint_tree_with_options(
///     source,
///     &tree,
///     svg_lint::LintOptions::default(),
///     None,
/// );
/// assert!(diagnostics.iter().any(|diag| diag.code == svg_lint::DiagnosticCode::DuplicateId));
/// # Ok(())
/// # }
/// ```
#[must_use]
pub fn lint_tree_with_options(
    source: &[u8],
    tree: &tree_sitter::Tree,
    options: LintOptions,
    overrides: Option<&LintOverrides>,
) -> Vec<SvgDiagnostic> {
    rules::check_all(source, tree, options, overrides, None)
}

/// Lint an already-parsed tree with explicit profile options, flag
/// overrides, and runtime [`CompatVerdict`](svg_data::CompatVerdict)
/// overrides.
///
/// `verdict_overrides` lets a caller replace the baked compat verdict for
/// named elements/attributes (e.g. from a freshly loaded BCD table) so the
/// advisory diagnostics — deprecation phrasing and the partial / prefix /
/// behind-flag hints — track current data. Passing `None` (or an empty
/// map) is exactly the baked behaviour of [`lint_tree_with_options`].
///
/// # Examples
///
/// ```rust
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let source = br#"<svg><rect id="dup"/><circle id="dup"/></svg>"#;
/// let mut parser = tree_sitter::Parser::new();
/// parser.set_language(&tree_sitter_svg::LANGUAGE.into())?;
/// let tree = parser.parse(source, None).ok_or("parse failed")?;
/// let diagnostics = svg_lint::lint_tree_with_compat(
///     source,
///     &tree,
///     svg_lint::LintOptions::default(),
///     None,
///     None,
/// );
/// assert!(diagnostics.iter().any(|diag| diag.code == svg_lint::DiagnosticCode::DuplicateId));
/// # Ok(())
/// # }
/// ```
#[must_use]
pub fn lint_tree_with_compat(
    source: &[u8],
    tree: &tree_sitter::Tree,
    options: LintOptions,
    overrides: Option<&LintOverrides>,
    verdict_overrides: Option<&VerdictOverrides>,
) -> Vec<SvgDiagnostic> {
    rules::check_all(source, tree, options, overrides, verdict_overrides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_svg_no_diagnostics() {
        let src = br#"<svg><rect x="0" y="0" width="10" height="10"/></svg>"#;
        let diags = lint(src);
        assert!(diags.is_empty(), "valid SVG: {diags:?}");
    }

    #[test]
    fn unknown_element() {
        let src = br"<svg><banana/></svg>";
        let diags = lint(src);
        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnknownElement),
            "unknown element: {diags:?}"
        );
        assert!(
            !diags.iter().any(|d| d.code == DiagnosticCode::InvalidChild),
            "unknown elements should not also trigger invalid child: {diags:?}"
        );
    }

    #[test]
    fn invalid_child_in_void_element() {
        // rect is Void — no children allowed
        let src = br"<svg><rect><circle/></rect></svg>";
        let diags = lint(src);
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::InvalidChild),
            "child in void element: {diags:?}"
        );
    }

    #[test]
    fn invalid_child_wrong_category() {
        // filter only allows FilterPrimitive + Descriptive children
        let src = br"<svg><filter><rect/></filter></svg>";
        let diags = lint(src);
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::InvalidChild),
            "rect in filter: {diags:?}"
        );
    }

    #[test]
    fn duplicate_id() {
        let src = br#"<svg><rect id="a"/><rect id="a"/></svg>"#;
        let diags = lint(src);
        assert!(
            diags.iter().any(|d| d.code == DiagnosticCode::DuplicateId),
            "duplicate ids: {diags:?}"
        );
    }

    #[test]
    fn rect_in_svg_is_valid() {
        let src = br"<svg><rect/></svg>";
        let diags = lint(src);
        let invalid = diags.iter().any(|d| d.code == DiagnosticCode::InvalidChild);
        assert!(!invalid, "rect in svg should be valid: {diags:?}");
    }

    #[test]
    fn nested_valid_structure() {
        let src = br"<svg><g><rect/><circle/></g></svg>";
        let diags = lint(src);
        assert!(diags.is_empty(), "valid nested: {diags:?}");
    }

    #[test]
    fn unique_ids_no_diagnostic() {
        let src = br#"<svg><rect id="a"/><rect id="b"/></svg>"#;
        let diags = lint(src);
        let dup = diags.iter().any(|d| d.code == DiagnosticCode::DuplicateId);
        assert!(!dup, "unique ids should not trigger: {diags:?}");
    }

    #[test]
    fn valid_generic_attribute_does_not_depend_on_bcd_catalog() {
        let src = br#"<svg><filter><feColorMatrix type="matrix"/></filter></svg>"#;
        let diags = lint(src);
        let unknown = diags
            .iter()
            .any(|d| d.code == DiagnosticCode::UnknownAttribute);
        assert!(
            !unknown,
            "valid generic attributes should not trigger unknown diagnostics: {diags:?}"
        );
    }

    #[test]
    fn html_child_inside_foreign_object_is_allowed() {
        let src = br#"
            <svg>
                <foreignObject>
                    <p xmlns="http://www.w3.org/1999/xhtml">HTML inside SVG</p>
                </foreignObject>
            </svg>
        "#;
        let diags = lint(src);
        assert!(
            diags.is_empty(),
            "foreignObject should allow foreign-namespace subtrees without SVG diagnostics: \
             {diags:?}"
        );
    }

    #[test]
    fn prefixed_svg_elements_are_linted() {
        let src = br#"<svg:svg xmlns:svg="http://www.w3.org/2000/svg"><svg:banana/></svg:svg>"#;
        let diags = lint(src);

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnknownElement),
            "prefixed svg elements should still be linted: {diags:?}"
        );
    }

    #[test]
    fn foreign_prefixed_elements_are_not_linted_as_svg() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd">
                <sodipodi:namedview id="namedview1"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "foreign prefixed elements must not be linted as SVG: {diags:?}"
        );
    }

    #[test]
    fn foreign_default_namespace_on_same_tag_skips_svg_linting() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg">
                <link href="style.css"
                      rel="stylesheet"
                      type="text/css"
                      xmlns="http://www.w3.org/1999/xhtml"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "same-tag foreign default namespace must not be linted as SVG: {diags:?}"
        );
    }

    #[test]
    fn prefixed_xhtml_metadata_element_skips_svg_linting() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:html="http://www.w3.org/1999/xhtml">
                <html:link href="style.css" rel="stylesheet" type="text/css"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "XHTML metadata elements bound by prefix must not be linted as SVG: {diags:?}"
        );
    }

    #[test]
    fn bare_link_without_namespace_override_is_flagged_unknown() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg">
                <link href="style.css" rel="stylesheet"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags
                .iter()
                .any(|diag| diag.code == DiagnosticCode::UnknownElement),
            "a bare `link` stays in the SVG namespace and is not SVG metadata: {diags:?}"
        );
    }

    #[test]
    fn prefixed_xhtml_meta_skips_svg_linting() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:html="http://www.w3.org/1999/xhtml">
                <html:meta name="author" content="kjanat"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "`{{http://www.w3.org/1999/xhtml}}meta` bound by prefix must not be linted as SVG: \
             {diags:?}"
        );
    }

    #[test]
    fn default_namespace_xhtml_meta_skips_svg_linting() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg">
                <meta xmlns="http://www.w3.org/1999/xhtml" name="author" content="kjanat"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "`{{http://www.w3.org/1999/xhtml}}meta` bound on the same tag must not be linted as \
             SVG: {diags:?}"
        );
    }

    #[test]
    fn bare_meta_without_namespace_override_is_flagged_unknown() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg">
                <meta name="author" content="kjanat"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags
                .iter()
                .any(|diag| diag.code == DiagnosticCode::UnknownElement),
            "a bare `meta` stays in the SVG namespace and is not SVG metadata: {diags:?}"
        );
    }

    #[test]
    fn metadata_host_exempts_every_descendant_from_svg_checks() {
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg"
                 xmlns:html="http://www.w3.org/1999/xhtml">
                <metadata>
                    <html:link href="style.css" rel="stylesheet"/>
                    <meta xmlns="http://www.w3.org/1999/xhtml" name="author" content="kjanat"/>
                    <not-an-svg-element/>
                </metadata>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "a `metadata` host exempts descendants whatever their namespace: {diags:?}"
        );
    }

    #[test]
    fn namespace_reset_stops_svg_linting() {
        let src = br#"<svg xmlns="http://www.w3.org/2000/svg"><g xmlns=""><rect><banana/></rect></g></svg>"#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "elements outside the svg namespace should be skipped: {diags:?}"
        );
    }

    #[test]
    fn nested_svg_reenters_linting_inside_foreign_content() {
        let src = br#"
            <svg>
                <foreignObject>
                    <svg xmlns="http://www.w3.org/2000/svg"><banana/></svg>
                </foreignObject>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnknownElement),
            "nested svg should re-enter linting: {diags:?}"
        );
    }

    #[test]
    fn unprefixed_html_inside_foreignobject_is_not_flagged() {
        // `<div>` carries no xmlns, so it inherits the namespace; `foreignObject`
        // clears the default so the div is foreign (HTML), not unknown SVG.
        let src = br#"
            <svg xmlns="http://www.w3.org/2000/svg">
                <foreignObject width="100" height="50">
                    <div>plain HTML content</div>
                </foreignObject>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnknownElement),
            "HTML inside foreignObject must not be flagged as unknown SVG: {diags:?}"
        );
    }

    #[test]
    fn prefixed_svg_elements_still_use_svg_validation_rules() {
        let src = br#"
            <svg xmlns:svg="http://www.w3.org/2000/svg">
                <svg:rect/>
                <svg:animate attributeName="width" dur="1s"/>
            </svg>
        "#;
        let diags = lint(src);

        assert!(
            diags.is_empty(),
            "prefixed svg:rect/svg:animate should lint like SVG elements: {diags:?}"
        );
    }

    // Claim: SVG 1.1 "When a <length> is used in an SVG presentation
    // attribute, the syntax must match the following pattern: length ::=
    // number (... | "%")?" (https://www.w3.org/TR/SVG11/types.html#DataTypeLength),
    // and SVG 2 "Replace all instances of <length> in grammar with [<length> |
    // <number>]" for the Value column grammar only
    // (https://svgwg.org/svg2-draft/types.html#presentation-attribute-css-value).
    #[test]
    fn nested_unitless_lengths_follow_the_profile() {
        let src = br#"<svg><rect clip="rect(0, 50, 50, 0)" filter="blur(2)"/></svg>"#;
        let invalid_values = |profile| {
            lint_with_options(
                src,
                LintOptions {
                    profile,
                    native: None,
                    edition: None,
                },
            )
            .into_iter()
            .filter(|d| d.code == DiagnosticCode::InvalidAttributeValue)
            .count()
        };
        assert_eq!(
            invalid_values(svg_data::SpecSnapshotId::Svg11Rec20110816),
            0
        );
        assert_eq!(
            invalid_values(svg_data::SpecSnapshotId::Svg2EditorsDraft),
            2
        );
    }

    // HTML: "If the attribute is present, its value must either be the empty
    // string or a value that is an ASCII case-insensitive match for the
    // attribute's canonical name, with no leading or trailing whitespace."
    // https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#boolean-attribute
    // ARIA true/false: "Value representing either true or false."
    // https://www.w3.org/TR/wai-aria-1.2/#valuetype_true-false
    #[test]
    fn lint_checks_catalogued_html_and_aria_booleans() {
        for (attribute, valid, invalid) in [
            ("autofocus", "AUTOFOCUS", "true"),
            ("aria-busy", "false", "autofocus"),
        ] {
            let diagnostics = |value| {
                let source = format!(r#"<svg><rect {attribute}="{value}"/></svg>"#);
                lint(source.as_bytes())
            };
            assert!(
                diagnostics(valid).iter().all(|d| !matches!(
                    d.code,
                    DiagnosticCode::InvalidAttributeValue | DiagnosticCode::UnknownAttribute
                )),
                "{attribute}={valid}"
            );
            assert!(
                diagnostics(invalid)
                    .iter()
                    .any(|d| d.code == DiagnosticCode::InvalidAttributeValue),
                "{attribute}={invalid}"
            );
        }
    }

    #[test]
    fn unsupported_attribute_is_distinct_from_unknown() {
        let src = br##"<svg><use href="#icon" banana="1"/></svg>"##;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnsupportedInProfile
                    && d.message.contains("href")),
            "href should be flagged as unsupported in svg 1.1: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnknownAttribute),
            "unknown generic attrs should stay separate from unsupported: {diags:?}"
        );
    }

    #[test]
    fn unsupported_attribute_does_not_also_emit_deprecated() {
        let src = br#"<svg baseProfile="full"/>"#;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg2Cr20181004,
                native: None,
                edition: None,
            },
        );

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnsupportedInProfile),
            "baseProfile should be unsupported in SVG 2: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::DeprecatedAttribute),
            "unsupported attrs should not also report deprecated: {diags:?}"
        );
    }

    #[test]
    fn missing_local_reference_definition_warns_with_attribute_name() {
        let src = br#"<svg><rect clip-path="url(#myClip)" filter="url(#myFilter)"/></svg>"#;
        let diags = lint(src);

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::MissingReferenceDefinition
                    && d.message.contains("clip-path")
                    && d.message.contains("#myClip")
            }),
            "clip-path missing definition should warn: {diags:?}"
        );
        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::MissingReferenceDefinition
                    && d.message.contains("filter")
                    && d.message.contains("#myFilter")
            }),
            "filter missing definition should warn: {diags:?}"
        );
    }

    #[test]
    fn existing_local_reference_definition_does_not_warn() {
        let src =
            br#"<svg><defs><clipPath id="myClip"/></defs><rect clip-path="url(#myClip)"/></svg>"#;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::MissingReferenceDefinition),
            "defined references should not warn: {diags:?}"
        );
    }

    #[test]
    fn references_match_decoded_local_fragments() {
        let src = concat!(
            r#"<svg><clipPath id="a.b"/><rect clip-path="url(#a%2Eb)"/>"#,
            r##"<use href="#a&#46;b"/><use xml:base="other.svg" href="#elsewhere"/>"##,
            r##"<rect clip-path="url(#a\2e b)" fill="url(#nope) red"/>"##,
            r##"<use href="#gone%2Ex"/></svg>"##,
        )
        .as_bytes();
        let missing: Vec<_> = lint(src)
            .into_iter()
            .filter(|d| d.code == DiagnosticCode::MissingReferenceDefinition)
            .map(|d| d.message)
            .collect();
        assert_eq!(missing.len(), 2, "{missing:?}");
        assert!(missing[0].contains("fill references #nope"), "{missing:?}");
        assert!(missing[1].contains("#gone.x"), "{missing:?}");
    }

    #[test]
    fn suppression_comment_disables_next_line_diagnostic() {
        let src = br#"<svg>
<!-- svg-lint-disable-next-line MissingReferenceDefinition -->
<rect clip-path="url(#myClip)"/>
</svg>"#;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::MissingReferenceDefinition),
            "next-line suppression should suppress missing reference diagnostics: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnusedSuppression),
            "used next-line suppression should not warn as unused: {diags:?}"
        );
    }

    #[test]
    fn suppression_comment_disables_file_diagnostic() {
        let src = br#"<!-- svg-lint-disable MissingReferenceDefinition -->
<svg><rect filter="url(#myFilter)"/></svg>"#;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::MissingReferenceDefinition),
            "file suppression should suppress missing reference diagnostics: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnusedSuppression),
            "used file suppression should not warn as unused: {diags:?}"
        );
    }

    #[test]
    fn unused_next_line_suppression_warns() {
        let src = br#"<svg>
<!-- svg-lint-disable-next-line MissingReferenceDefinition -->
<rect fill="red"/>
</svg>"#;
        let diags = lint(src);

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message.contains("MissingReferenceDefinition")
                    && d.start_row == 1
            }),
            "unused next-line suppression should warn on the comment line: {diags:?}"
        );
    }

    #[test]
    fn unused_file_suppression_warns() {
        let src = br#"<!-- svg-lint-disable MissingReferenceDefinition -->
<svg><rect fill="red"/></svg>"#;
        let diags = lint(src);

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message.contains("MissingReferenceDefinition")
                    && d.start_row == 0
            }),
            "unused file suppression should warn on the comment line: {diags:?}"
        );
    }

    #[test]
    fn unused_suppression_warning_can_be_suppressed_on_next_line() {
        let src = br#"<svg>
<!-- svg-lint-disable-next-line UnusedSuppression -->
<!-- svg-lint-disable-next-line MissingReferenceDefinition -->
<rect fill="red"/>
</svg>"#;
        let diags = lint(src);

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message == "Unused suppression for UnusedSuppression."
                    && d.start_row == 1
            }),
            "the first UnusedSuppression in a run should still be reported as unused: {diags:?}"
        );
        assert!(
            !diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message == "Unused suppression for MissingReferenceDefinition."
                    && d.start_row == 2
            }),
            "next-line UnusedSuppression should suppress the following directive's unused \
             warning: {diags:?}"
        );
    }

    #[test]
    fn unused_suppression_is_reported_per_unused_entry() {
        let src = br#"<svg>
<!-- svg-lint-disable-next-line UnusedSuppression -->
<!-- svg-lint-disable-next-line DuplicateId, InvalidChild, UnusedSuppression -->
<filter id="bad-filter">
  <!-- svg-lint-disable-next-line InvalidChild, UnusedSuppression -->
  <rect x="0" y="0" width="10" height="10"/>
</filter>
</svg>"#;
        let diags = lint(src);

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message == "Unused suppression for UnusedSuppression."
                    && d.start_row == 1
            }),
            "the first UnusedSuppression in the run should be reported: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| { d.code == DiagnosticCode::UnusedSuppression && d.start_row == 2 }),
            "the outer directive's unused warning should be fully suppressed by the previous \
             comment: {diags:?}"
        );
        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnusedSuppression
                    && d.message == "Unused suppression for UnusedSuppression."
                    && d.start_row == 4
            }),
            "the nested directive should still report its own unused UnusedSuppression entry: \
             {diags:?}"
        );
    }

    #[test]
    fn multiline_tag_suppression_covers_attr_on_later_line() {
        let src = br##"<svg>
<defs><g id="icon"/></defs>
<!-- svg-lint-disable-next-line UnsupportedInProfile -->
<use
	href="#icon"/>
</svg>"##;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnsupportedInProfile),
            "directive before multiline tag should suppress attribute diagnostics on later rows: \
             {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnusedSuppression),
            "used multiline suppression should not be reported as unused: {diags:?}"
        );
    }

    #[test]
    fn multiline_tag_suppression_does_not_reach_next_element() {
        let src = br##"<svg>
<defs><g id="icon"/></defs>
<!-- svg-lint-disable-next-line UnsupportedInProfile -->
<rect x="0" y="0" width="10" height="10"/>
<use href="#icon"/>
</svg>"##;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );

        assert!(
            diags.iter().any(|d| {
                d.code == DiagnosticCode::UnsupportedInProfile && d.message.contains("href")
            }),
            "directive should not suppress diagnostics on a different element: {diags:?}"
        );
    }

    #[test]
    fn single_line_tag_suppression_still_works() {
        let src = br#"<svg>
<!-- svg-lint-disable-next-line DeprecatedAttribute -->
<text clip="rect(0,100,100,0)">deprecated</text>
</svg>"#;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::DeprecatedAttribute),
            "single-line tag suppression should still work: {diags:?}"
        );
    }

    #[test]
    fn multiline_tag_suppression_multiple_deprecated_attrs() {
        let src = br##"<svg>
<!-- svg-lint-disable-next-line DeprecatedAttribute -->
<text x="10" y="260"
	clip="rect(0,100,100,0)"
	font-stretch="condensed"
	xlink:href="#foo">multiple deprecated</text>
</svg>"##;
        let diags = lint(src);

        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::DeprecatedAttribute),
            "all deprecated attrs in multiline tag should be suppressed: {diags:?}"
        );
    }

    #[test]
    fn empty_overrides_preserve_catalog_behavior() -> Result<(), Box<dyn std::error::Error>> {
        let src = br"<svg><rect/></svg>";
        let without = lint(src);

        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let overrides = LintOverrides {
            attribute_contexts: std::collections::HashMap::new(),
            elements: std::collections::HashMap::new(),
            attributes: std::collections::HashMap::new(),
        };
        let with = lint_tree(src, &tree, Some(&overrides));
        assert_eq!(without, with, "empty overrides should match catalog");
        Ok(())
    }

    #[test]
    fn retained_obsolete_attribute_emits_spec_diagnostic() {
        let src = br#"<svg><text glyph-orientation-vertical="0">deprecated</text></svg>"#;
        let diags = lint(src);

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::ObsoleteAttribute
                    && d.message.contains("#GlyphOrientationVerticalProperty")),
            "retained obsolete attribute should cite the spec: {diags:?}"
        );
    }

    #[test]
    fn overrides_can_clear_compat_deprecation() -> Result<(), Box<dyn std::error::Error>> {
        let src = br#"<svg><text clip="rect(0,100,100,0)">deprecated</text></svg>"#;

        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let mut attributes = std::collections::HashMap::new();
        attributes.insert(
            "clip".to_string(),
            CompatFlags {
                deprecated: false,
                experimental: false,
            },
        );
        let overrides = LintOverrides {
            attribute_contexts: std::collections::HashMap::new(),
            elements: std::collections::HashMap::new(),
            attributes,
        };

        let diags = lint_tree(src, &tree, Some(&overrides));
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::DeprecatedAttribute),
            "runtime overrides should replace compat deprecation flags: {diags:?}"
        );
        Ok(())
    }

    #[test]
    fn xlink_advisories_preserve_the_attribute_subject() -> Result<(), Box<dyn std::error::Error>> {
        let source = br##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><g id="icon"/><use xlink:href="#icon"/></svg>"##;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into())?;
        let tree = parser.parse(source, None).ok_or("tree")?;
        let mut overrides = VerdictOverrides::default();
        overrides.attributes.insert(
            "xlink:href".into(),
            svg_data::CompatVerdict {
                recommendation: svg_data::VerdictRecommendation::Caution,
                headline_template: "limited support",
                reasons: vec![
                    svg_data::VerdictReason::PartialImplementationIn("chrome".into()),
                    svg_data::VerdictReason::PrefixRequiredIn {
                        browser: "firefox".into(),
                        prefix: "test-".into(),
                    },
                    svg_data::VerdictReason::BehindFlagIn("safari".into()),
                ],
            },
        );
        let diagnostics = lint_tree_with_compat(
            source,
            &tree,
            LintOptions::default(),
            None,
            Some(&overrides),
        );
        for code in [
            DiagnosticCode::DeprecatedAttribute,
            DiagnosticCode::PartialImplementation,
            DiagnosticCode::PrefixRequired,
            DiagnosticCode::BehindFlag,
        ] {
            let diagnostic = diagnostics
                .iter()
                .find(|d| d.code == code)
                .ok_or("expected lifecycle/advisory diagnostic")?;
            assert!(
                diagnostic.message.starts_with("xlink:href "),
                "{diagnostic:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn verdict_override_changes_attribute_advisory() -> Result<(), Box<dyn std::error::Error>> {
        // `width` on `<rect>` carries no behind-flag hint by default. A
        // runtime verdict override (standing in for a newer BCD load)
        // injects a `BehindFlagIn` reason, which must surface as a
        // `BehindFlag` advisory — proving the override reaches the hint
        // path, not just the deprecation-flag path.
        let src = br#"<svg><rect width="10" height="10"/></svg>"#;

        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let baseline = lint_tree_with_compat(src, &tree, LintOptions::default(), None, None);
        assert!(
            !baseline
                .iter()
                .any(|d| d.code == DiagnosticCode::BehindFlag),
            "baseline must not flag a behind-flag hint on rect@width: {baseline:?}"
        );

        let verdict = svg_data::CompatVerdict {
            recommendation: svg_data::VerdictRecommendation::Caution,
            headline_template: "behind a flag",
            reasons: vec![svg_data::VerdictReason::BehindFlagIn("chrome".to_owned())],
        };

        let mut attributes = std::collections::HashMap::new();
        attributes.insert("width".to_string(), verdict);
        let verdict_overrides = VerdictOverrides {
            attribute_contexts: std::collections::HashMap::new(),
            elements: std::collections::HashMap::new(),
            attributes,
        };

        let diags = lint_tree_with_compat(
            src,
            &tree,
            LintOptions::default(),
            None,
            Some(&verdict_overrides),
        );
        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::BehindFlag && d.message.contains("chrome")),
            "verdict override must surface the injected behind-flag hint: {diags:?}"
        );
        Ok(())
    }

    #[test]
    fn svg_native_flags_unsupported_element_and_attribute() -> Result<(), Box<dyn std::error::Error>>
    {
        // `clipPath` (element) and `clip-path` (attribute) are valid SVG 2 but
        // unsupported by SVG Native; enabling the native constraint flags both
        // as `UnsupportedInProfile`.
        let src =
            br#"<svg xmlns="http://www.w3.org/2000/svg"><clipPath id="c"/><rect clip-path="url(#c)"/></svg>"#;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let options = LintOptions {
            profile: svg_data::SpecSnapshotId::Svg2EditorsDraft,
            native: Some(svg_data::profile::svg_native()),
            edition: None,
        };
        let diags = lint_tree_with_options(src, &tree, options, None);
        let messages: Vec<&str> = diags
            .iter()
            .filter(|d| d.code == DiagnosticCode::UnsupportedInProfile)
            .map(|d| d.message.as_str())
            .collect();
        assert!(
            messages.iter().any(|m| m.contains("clipPath")),
            "unsupported element flagged: {messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("clip-path")),
            "unsupported attribute flagged: {messages:?}"
        );
        Ok(())
    }

    #[test]
    fn svg_1_0_edition_accepts_element_the_svg_1_1_snapshot_dropped()
    -> Result<(), Box<dyn std::error::Error>> {
        use svg_data::{edition::Series, inventory};

        // `definition-src` is an SVG 1.0 font element that the SVG 1.1 snapshot
        // (which `version="1.0"` collapses to) no longer carries. Linting it
        // against the bare 1.1 snapshot rejects it; routing through the SVG 1.0
        // edition must accept it.
        let svg10 =
            inventory::for_edition(&inventory::EditionId::dated(Series::Svg10, "2001-09-04"))
                .ok_or("no SVG 1.0 edition inventory")?;
        assert!(
            svg10.elements.iter().any(|e| e.name == "definition-src"),
            "fixture assumption: definition-src is an SVG 1.0 element"
        );

        let src = br#"<svg version="1.0"><definition-src/></svg>"#;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;
        let base = svg_data::SpecSnapshotId::Svg11Rec20110816;

        // Without the edition, the 1.1 snapshot rejects it.
        let snapshot_only = lint_tree_with_options(
            src,
            &tree,
            LintOptions {
                profile: base,
                native: None,
                edition: None,
            },
            None,
        );
        assert!(
            snapshot_only
                .iter()
                .any(|d| d.code == DiagnosticCode::UnsupportedInProfile
                    && d.message.contains("definition-src")),
            "control: 1.1 snapshot alone rejects definition-src: {snapshot_only:?}"
        );

        // With the SVG 1.0 edition as authority, it is accepted.
        let with_edition = lint_tree_with_options(
            src,
            &tree,
            LintOptions {
                profile: base,
                native: None,
                edition: Some(svg10),
            },
            None,
        );
        assert!(
            !with_edition
                .iter()
                .any(|d| d.message.contains("definition-src")),
            "SVG 1.0 edition must accept definition-src: {with_edition:?}"
        );
        Ok(())
    }

    #[test]
    fn svg_1_1_edition_accepts_lang_alias_for_xml_lang() -> Result<(), Box<dyn std::error::Error>> {
        use svg_data::inventory;

        let svg11 = inventory::for_edition(&inventory::EditionId::for_snapshot(
            svg_data::SpecSnapshotId::Svg11Rec20110816,
        ))
        .ok_or("no SVG 1.1 edition inventory")?;
        let src = br#"<svg><text lang="en">hello</text></svg>"#;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let diags = lint_tree_with_options(
            src,
            &tree,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: Some(svg11),
            },
            None,
        );
        assert!(
            diags.iter().all(|diag| {
                diag.code != DiagnosticCode::UnsupportedInProfile || !diag.message.contains("lang")
            }),
            "SVG 1.1 edition must accept lang as xml:lang alias: {diags:?}"
        );
        Ok(())
    }

    #[test]
    fn shapes_allow_animation_and_tspan_rejects_text() {
        let invalid_child = |src: &[u8]| {
            lint(src)
                .iter()
                .any(|d| d.code == DiagnosticCode::InvalidChild)
        };
        // Animation elements ARE valid children of shapes…
        assert!(
            !invalid_child(br#"<svg><rect width="1" height="1"><animate attributeName="x" dur="1s"/></rect></svg>"#),
            "animate is a valid child of rect"
        );
        // …but other shapes are not.
        assert!(
            invalid_child(br#"<svg><rect width="1" height="1"><circle r="1"/></rect></svg>"#),
            "circle is not a valid child of rect"
        );
        // tspan accepts inline text content but not the text container.
        assert!(
            invalid_child(br"<svg><text><tspan><text>x</text></tspan></text></svg>"),
            "text is not a valid child of tspan"
        );
    }

    #[test]
    fn baseprofile_in_svg2_fires_unsupported_not_obsolete() {
        // Post-Phase-1 data audit: baseProfile was removed from the SVG 2
        // snapshot membership entirely, so lookups against an SVG 2 profile
        // return `UnsupportedInProfile` (Error severity), NOT a Present+
        // Obsolete lifecycle. This test locks in the audit result — if
        // baseProfile ever reappears in SVG 2 membership, this test will
        // fail and force a review.
        let src = br#"<svg baseProfile="full"></svg>"#;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg2EditorsDraft,
                native: None,
                edition: None,
            },
        );

        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::UnsupportedInProfile
                    && d.message.contains("baseProfile")),
            "baseProfile must fire UnsupportedInProfile in SVG 2: {diags:?}"
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::ObsoleteAttribute),
            "UnsupportedInProfile and ObsoleteAttribute are disjoint branches — only one should \
             fire: {diags:?}"
        );
    }

    #[test]
    fn xlink_href_is_clean_under_declared_svg11_profile() {
        // xlink:href was the canonical linking attribute in SVG 1.1; its
        // "deprecated" status in BCD reflects SVG 2's replacement by
        // `href`, not any SVG-1.1-era deprecation. When the caller has
        // explicitly selected the SVG 1.1 profile, they are working in
        // the era where xlink:href was standard — latest-era BCD advice
        // is noise. No lifecycle diagnostic should fire.
        let src =
            br##"<svg xmlns:xlink="http://www.w3.org/1999/xlink"><defs><g id="icon"/></defs><use xlink:href="#icon"/></svg>"##;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::ObsoleteAttribute
                    || d.code == DiagnosticCode::DeprecatedAttribute),
            "xlink:href must be clean under SVG 1.1 profile: {diags:?}"
        );
    }

    #[test]
    fn obsolete_attribute_message_preserves_both_spec_and_bcd_origins() {
        let src = br#"<svg><text glyph-orientation-vertical="0">x</text></svg>"#;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg2EditorsDraft,
                native: None,
                edition: None,
            },
        );

        let dep = diags
            .iter()
            .find(|d| d.code == DiagnosticCode::ObsoleteAttribute);
        assert!(
            dep.is_some_and(|d| d.message.contains("BCD-deprecated")
                && d.message.contains("SVG specification:")),
            "both sources should remain identifiable: {diags:?}"
        );
    }

    #[test]
    fn clear_runtime_flags_preserve_spec_status_and_exact_element_context()
    -> Result<(), Box<dyn std::error::Error>> {
        let source = br#"<svg><text glyph-orientation-vertical="0"/><style type="text/css"></style><animateTransform type="rotate"/></svg>"#;
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into())?;
        let tree = parser.parse(source, None).ok_or("tree")?;
        let clear = CompatFlags {
            deprecated: false,
            experimental: false,
        };
        let mut flags = LintOverrides::default();
        flags
            .attributes
            .insert("glyph-orientation-vertical".into(), clear);
        flags.attributes.insert(
            "type".into(),
            CompatFlags {
                deprecated: true,
                experimental: true,
            },
        );
        flags
            .attribute_contexts
            .insert(("style".into(), "type".into()), clear);
        flags
            .attribute_contexts
            .insert(("animateTransform".into(), "type".into()), clear);
        let mut verdicts = VerdictOverrides::default();
        verdicts.attributes.insert(
            "glyph-orientation-vertical".into(),
            svg_data::CompatVerdict {
                recommendation: svg_data::VerdictRecommendation::Safe,
                headline_template: "safe to use",
                reasons: Vec::new(),
            },
        );
        for profile in [
            svg_data::SpecSnapshotId::Svg11Rec20110816,
            svg_data::SpecSnapshotId::LATEST,
        ] {
            let diagnostics = lint_tree_with_compat(
                source,
                &tree,
                LintOptions {
                    profile,
                    native: None,
                    edition: None,
                },
                Some(&flags),
                Some(&verdicts),
            );
            let obsolete: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.code == DiagnosticCode::ObsoleteAttribute)
                .collect();
            if profile == svg_data::SpecSnapshotId::LATEST {
                assert_eq!(obsolete.len(), 2, "{diagnostics:?}");
                assert!(
                    obsolete
                        .iter()
                        .all(|d| d.message.contains("SVG specification:"))
                );
                assert!(
                    !obsolete
                        .iter()
                        .any(|d| d.message.contains("BCD-deprecated"))
                );
                assert!(
                    obsolete
                        .iter()
                        .any(|d| d.message.contains("#StyleElementTypeAttribute"))
                );
            } else {
                assert!(obsolete.is_empty(), "{diagnostics:?}");
            }
            assert!(
                !diagnostics
                    .iter()
                    .any(|d| d.code == DiagnosticCode::DeprecatedAttribute),
                "exact clear overrides must beat global flags: {diagnostics:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn svg_xml_space_deprecation_preserves_xml_metadata_and_older_profiles() {
        let source =
            br#"<svg xml:space="preserve" xml:lang="en" xmlns="http://www.w3.org/2000/svg"/>"#;
        for (profile, deprecated) in [
            (svg_data::SpecSnapshotId::Svg11Rec20110816, false),
            (svg_data::SpecSnapshotId::LATEST, true),
        ] {
            let diagnostics = lint_with_options(
                source,
                LintOptions {
                    profile,
                    native: None,
                    edition: None,
                },
            );
            assert_eq!(
                diagnostics
                    .iter()
                    .any(|d| d.code == DiagnosticCode::DeprecatedAttribute
                        && d.message.contains("xml:space")
                        && d.message.contains("#XMLSpaceAttribute")),
                deprecated,
                "{diagnostics:?}"
            );
            assert!(
                !diagnostics
                    .iter()
                    .any(|d| d.code == DiagnosticCode::UnknownAttribute),
                "XML metadata is not unknown SVG: {diagnostics:?}"
            );
        }
    }

    #[test]
    fn glyph_orientation_vertical_is_clean_under_declared_svg11_profile() {
        // Symmetry with xlink:href: under the user-declared SVG 1.1
        // profile, BCD-deprecated is latest-era advice that doesn't apply.
        let src = br#"<svg><text glyph-orientation-vertical="0">x</text></svg>"#;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );
        assert!(
            !diags
                .iter()
                .any(|d| d.code == DiagnosticCode::ObsoleteAttribute
                    || d.code == DiagnosticCode::DeprecatedAttribute),
            "glyph-orientation-vertical must be clean under SVG 1.1: {diags:?}"
        );
    }

    #[test]
    fn partial_implementation_fires_as_info_on_color_interpolation() {
        // `color-interpolation` ships with `partial_implementation: true`
        // on chrome/edge/safari in live BCD. The PartialImplementation
        // advisory must fire at Information severity without blocking
        // the document.
        let src = br#"<svg><rect color-interpolation="sRGB"/></svg>"#;
        let diags = lint(src);

        let partial = diags
            .iter()
            .find(|d| d.code == DiagnosticCode::PartialImplementation);
        assert!(
            partial.is_some(),
            "color-interpolation should fire PartialImplementation: {diags:?}"
        );
        assert_eq!(
            partial.map(|d| d.severity),
            Some(Severity::Information),
            "PartialImplementation must be advisory (Information severity): {diags:?}"
        );
        assert!(
            partial.is_some_and(|d| d.message.contains("color-interpolation")
                && d.message.contains("partial implementation")),
            "message should name the attribute + state: {diags:?}"
        );
    }

    #[test]
    fn stable_feature_emits_no_compat_hints() {
        // Regression guard: a fully-Safe verdict (e.g. `<rect x y width
        // height>`) must not trigger any of the new advisory codes.
        // Otherwise the problems panel would be flooded with noise on
        // every document.
        let src = br#"<svg><rect x="0" y="0" width="10" height="10"/></svg>"#;
        let diags = lint(src);

        for code in [
            DiagnosticCode::PartialImplementation,
            DiagnosticCode::PrefixRequired,
            DiagnosticCode::BehindFlag,
            DiagnosticCode::ObsoleteAttribute,
            DiagnosticCode::ObsoleteElement,
        ] {
            assert!(
                !diags.iter().any(|d| d.code == code),
                "stable feature should not fire {code:?}: {diags:?}"
            );
        }
    }

    #[test]
    fn overrides_can_mark_stable_elements_experimental() -> Result<(), Box<dyn std::error::Error>> {
        let src = br"<svg><rect/></svg>";

        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&tree_sitter_svg::LANGUAGE.into()).ok();
        let tree = parser.parse(src, None).ok_or("parse")?;

        let mut elements = std::collections::HashMap::new();
        elements.insert(
            "rect".to_string(),
            CompatFlags {
                deprecated: false,
                experimental: true,
            },
        );
        let overrides = LintOverrides {
            attribute_contexts: std::collections::HashMap::new(),
            elements,
            attributes: std::collections::HashMap::new(),
        };

        let diags = lint_tree(src, &tree, Some(&overrides));
        assert!(
            diags
                .iter()
                .any(|d| d.code == DiagnosticCode::ExperimentalElement),
            "runtime overrides should add experimental element diagnostics: {diags:?}"
        );
        Ok(())
    }

    #[test]
    fn spec_declarator_attributes_clean_under_declared_profile() {
        // `version` and `baseProfile` were the SVG 1.1 way to declare the
        // profile a document targets. Under the SVG 1.1 profile they must
        // be silent — any diagnostic is noise on the document's own
        // profile-declaration tags. This is the end-state the doc-driven
        // profile swap has been building toward.
        let src = br#"<svg version="1.1" baseProfile="full" xmlns="http://www.w3.org/2000/svg"/>"#;
        let diags = lint_with_options(
            src,
            LintOptions {
                profile: svg_data::SpecSnapshotId::Svg11Rec20110816,
                native: None,
                edition: None,
            },
        );
        assert!(
            diags.is_empty(),
            "version/baseProfile must not diagnose under their own declared profile: {diags:?}"
        );
    }
}
