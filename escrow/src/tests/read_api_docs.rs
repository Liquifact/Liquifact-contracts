//! Documentation conformance tests for `docs/escrow-read-api.md`.
//!
//! Ensures every read-view heading (`## \`name(...\`` or `### \`name(...\``) in
//! `docs/escrow-read-api.md` maps to a real `#[contractimpl]` entrypoint on
//! [`LiquifactEscrow`] (queried via Soroban's generated [`ContractFunctionSet`]
//! without requiring a WASM build) or is explicitly listed in [`PENDING`] with a
//! reason comment.

use crate::LiquifactEscrow;
use soroban_sdk::{testutils::ContractFunctionSet, Env};
use std::collections::BTreeSet;

/// The read-API reference, embedded at compile time so the test cannot drift from the file.
const READ_API_DOCS: &str = include_str!("../../../docs/escrow-read-api.md");

/// Documented views that tracked issues will add to [`LiquifactEscrow`].
///
/// Every entry must have a reason comment explaining why it is still pending.
/// Remove an entry as soon as the corresponding contract entrypoint lands.
const PENDING: &[(&str, &str)] = &[
    // Tracked view: consolidated O(1) collateral state (commitment + limit) is documented
    // ahead of implementation in `LiquifactEscrow`.
    (
        "get_collateral_state",
        "tracked issue: consolidated O(1) collateral commitment + limit view not yet in LiquifactEscrow",
    ),
];

/// Parses `## \`name(\`` and `### \`name(\`` (or deeper) headings from a Markdown document,
/// ignoring fenced code blocks and non-function headings (e.g. section titles or struct fields).
fn documented_views(doc: &str) -> Vec<String> {
    let mut views = Vec::new();
    let mut in_fence = false;

    for line in doc.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }

        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if hashes < 2 {
            continue;
        }
        let Some(rest) = trimmed[hashes..].strip_prefix(' ') else {
            continue;
        };
        let Some(after_tick) = rest.trim_start().strip_prefix('`') else {
            continue;
        };
        let Some((name, _)) = after_tick.split_once('(') else {
            continue;
        };
        if !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            views.push(name.to_string());
        }
    }

    views
}

/// Returns `true` iff `name` is registered as a `#[contractimpl]` entrypoint on
/// [`LiquifactEscrow`] (across `lib.rs`, `legal_hold.rs`, and any other impl modules).
///
/// Uses Soroban's generated [`ContractFunctionSet`] directly so no WASM build is needed:
/// unregistered names return `Ok(None)` without invoking anything, while registered names
/// either return `Ok(Some(_))` or panic (e.g. on arity mismatch or uninitialized state)
/// after releasing the registry lock.
fn is_contract_entrypoint(env: &Env, name: &str) -> bool {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ContractFunctionSet::call(&LiquifactEscrow, name, env.clone(), &[])
    }));
    !matches!(result, Ok(None))
}

fn is_pending(name: &str) -> bool {
    PENDING.iter().any(|(pending_name, _)| *pending_name == name)
}

/// Returns every documented view heading that is neither a real [`LiquifactEscrow`]
/// entrypoint nor listed in [`PENDING`].
fn doc_problems(env: &Env, doc: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut problems = Vec::new();

    for name in documented_views(doc) {
        if !seen.insert(name.clone()) {
            continue;
        }
        if !is_contract_entrypoint(env, &name) && !is_pending(&name) {
            problems.push(format!(
                "`{name}` is documented in docs/escrow-read-api.md but is not a LiquifactEscrow entrypoint or PENDING"
            ));
        }
    }

    problems
}

#[test]
fn documented_read_views_exist_or_are_pending() {
    let env = Env::default();
    let views = documented_views(READ_API_DOCS);
    assert!(
        !views.is_empty(),
        "parser found no view headings in docs/escrow-read-api.md"
    );

    let problems = doc_problems(&env, READ_API_DOCS);
    assert!(
        problems.is_empty(),
        "docs/escrow-read-api.md has headings that do not map to LiquifactEscrow entrypoints:\n  {}",
        problems.join("\n  ")
    );
}

#[test]
fn pending_entries_have_reasons_and_are_still_unimplemented() {
    let env = Env::default();
    let documented: BTreeSet<String> = documented_views(READ_API_DOCS).into_iter().collect();
    let mut seen = BTreeSet::new();

    for (name, reason) in PENDING {
        assert!(
            seen.insert(*name),
            "PENDING entry `{name}` is listed more than once"
        );
        assert!(
            !reason.trim().is_empty(),
            "PENDING entry `{name}` must have a non-empty reason"
        );
        assert!(
            documented.contains(*name),
            "PENDING entry `{name}` is no longer documented in docs/escrow-read-api.md; remove it"
        );
        assert!(
            !is_contract_entrypoint(&env, name),
            "PENDING entry `{name}` is now implemented on LiquifactEscrow; remove it from PENDING"
        );
    }
}

#[test]
fn checker_flags_invented_view_name() {
    let env = Env::default();
    let doc = format!(
        "{READ_API_DOCS}\n\n## `get_invented_view() → u64`\n\n### `is_bogus_view(investor: Address) → bool`\n"
    );
    let problems = doc_problems(&env, &doc);
    assert!(
        problems.iter().any(|p| p.contains("`get_invented_view`")),
        "expected invented ## heading to be flagged, got: {problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("`is_bogus_view`")),
        "expected invented ### heading to be flagged, got: {problems:?}"
    );
    assert_eq!(problems.len(), 2, "unexpected extra problems: {problems:?}");
}

#[test]
fn parser_ignores_section_titles_struct_headings_and_fenced_code() {
    let sample = "\
## Core Escrow State

### `get_escrow() → InvoiceEscrow`

### `CollateralState` fields

```markdown
## `not_a_real_heading_inside_fence() → u32`
```

## `is_fully_funded() → bool`
";
    assert_eq!(
        documented_views(sample),
        vec!["get_escrow".to_string(), "is_fully_funded".to_string()]
    );
}
