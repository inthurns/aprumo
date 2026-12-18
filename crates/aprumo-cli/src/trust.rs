//! `.trust` in handlers and `trust.lock`.
//!
//! Every `x.trust("reason")` in the `do` of a `define_handler!` is listed
//! by `base check`, with its file, line and reason. Each must have its
//! entry in `trust.lock` (a file under CODEOWNERS), and every entry must
//! still match one: a new `.trust`, one moved to another `op!` argument or
//! with another expression or reason fails the check until the lock says
//! so.
//!
//! An entry is one line, keyed by what does not move with an edit
//! elsewhere in the file:
//!
//! ```text
//! <handler> op<index>.<argument> #<occurrence> <hash> <reason>
//! <handler> deliver<index>.to #<occurrence> <hash> <reason>
//! ```
//!
//! - `<index>`: the `op!` (or the `deliver`) in the `do`, counted from 0
//!   in the order written, each kind on its own (as `define_handler!`
//!   numbers them);
//! - `<argument>`: `target`, or the input field (`op!`); `to`, the
//!   recipient (`deliver`);
//! - `<occurrence>`: the `.trust` in the handler, counted from 0;
//! - `<hash>`: the first 16 hex digits of the SHA-256 of the trusted
//!   expression's tokens (domain [`EXPR_DOMAIN`]);
//! - `<reason>`: the literal, as written.
//!
//! Blank lines and lines starting with `#` are comments. The file and line
//! of each `.trust` are shown, never part of the key.
//!
//! What is checked is the catalog: every `.trust` `define_handler!`
//! compiled, as each handler's `HandlerMeta::trusts` lists it, a `.trust`
//! written by a `macro_rules!` included ([`from_handlers`]). The source is
//! read only to show where each one is; one the source does not show (a
//! macro wrote it) is shown at [`GENERATED`].
// Refs: plan 0.3; D12; RV-32; plan 0.3 R3.

use aprumo::handler::{HandlerRun, TrustCall};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use sha2::{Digest, Sha256};
use syn::visit::Visit;

use crate::check::Finding;

/// Domain of the hash of a trusted expression.
pub const EXPR_DOMAIN: &[u8] = b"aprumo/trust-expr/v1";
/// Hex digits of the hash kept in an entry.
pub const HASH_DIGITS: usize = 16;
/// The file shown for a `.trust` the source does not show (a macro wrote
/// it); its line is 0.
pub const GENERATED: &str = "(written by a macro)";

/// One `.trust` found in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustUse {
    /// The file.
    pub file: String,
    /// The line of `.trust`.
    pub line: usize,
    /// The handler.
    pub handler: String,
    /// The `op!` (or the `deliver`) it is an argument of, with its index
    /// in the `do` (the `op!`s and the `deliver`s counted apart).
    pub call: TrustCall,
    /// `target` or the input field (`op!`), `to` (`deliver`).
    pub argument: String,
    /// The `.trust`'s index in the handler.
    pub occurrence: usize,
    /// The hash of the trusted expression.
    pub hash: String,
    /// The reason.
    pub reason: String,
}

impl TrustUse {
    /// Its `trust.lock` line.
    pub fn entry(&self) -> String {
        let (call, index) = match self.call {
            TrustCall::Op(index) => ("op", index),
            TrustCall::Deliver(index) => ("deliver", index),
        };
        format!(
            "{} {call}{index}.{} #{} {} {}",
            self.handler, self.argument, self.occurrence, self.hash, self.reason
        )
    }
}

/// Every `.trust` in the handlers of `sources` (`(file, text)`), in order.
/// A file that does not parse is reported by the rest of the check.
pub fn trust_uses(sources: &[(String, String)]) -> Vec<TrustUse> {
    let mut found = Vec::new();
    for (file, text) in sources {
        let Ok(parsed) = syn::parse_file(text) else {
            continue;
        };
        let mut scan = Handlers {
            file,
            found: &mut found,
        };
        scan.visit_file(&parsed);
    }
    found
}

/// Every `.trust` of the catalog's `handlers`, in order, each shown at the
/// file and line of the matching one of `source_uses` (same handler, `op!`,
/// argument and occurrence), or at [`GENERATED`].
pub fn from_handlers(handlers: &[HandlerRun], source_uses: &[TrustUse]) -> Vec<TrustUse> {
    let mut found = Vec::new();
    for handler in handlers {
        for site in handler.meta.trusts {
            let shown = source_uses.iter().find(|u| {
                u.handler == handler.meta.name
                    && u.call == site.at.call
                    && u.argument == site.at.argument
                    && u.occurrence == site.at.occurrence
            });
            let (file, line) = match shown {
                Some(u) => (u.file.clone(), u.line),
                None => (GENERATED.to_owned(), 0),
            };
            found.push(TrustUse {
                file,
                line,
                handler: handler.meta.name.to_owned(),
                call: site.at.call,
                argument: site.at.argument.to_owned(),
                occurrence: site.at.occurrence,
                hash: expr_hash(site.expr),
                reason: site.reason.to_owned(),
            });
        }
    }
    found
}

/// The findings of the `.trust` uses against the lock's text (`None`: no
/// `--trust-lock` given).
pub fn check_lock(uses: &[TrustUse], lock: Option<&str>) -> Vec<Finding> {
    let mut findings: Vec<Finding> = uses
        .iter()
        .map(|u| Finding::TrustListed {
            file: u.file.clone(),
            line: u.line,
            handler: u.handler.clone(),
            reason: u.reason.clone(),
        })
        .collect();
    let Some(lock) = lock else {
        if let Some(first) = uses.first() {
            findings.push(Finding::TrustLockMissing {
                count: uses.len(),
                first: first.entry(),
            });
        }
        return findings;
    };
    let entries: Vec<&str> = lock
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    for u in uses {
        let entry = u.entry();
        if !entries.contains(&entry.as_str()) {
            findings.push(Finding::TrustUnlocked {
                file: u.file.clone(),
                line: u.line,
                entry,
            });
        }
    }
    for entry in entries {
        if !uses.iter().any(|u| u.entry() == entry) {
            findings.push(Finding::TrustStale {
                entry: entry.to_owned(),
            });
        }
    }
    findings
}

struct Handlers<'a> {
    file: &'a str,
    found: &'a mut Vec<TrustUse>,
}

impl<'ast> Visit<'ast> for Handlers<'_> {
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let named = mac
            .path
            .segments
            .last()
            .is_some_and(|s| s.ident == "define_handler");
        if named {
            self.handler(&mac.tokens);
        }
        syn::visit::visit_macro(self, mac);
    }
}

impl Handlers<'_> {
    /// The `.trust`s of one `define_handler! { name, ..., do: ..., }`.
    fn handler(&mut self, tokens: &TokenStream) {
        let tokens: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let Some(TokenTree::Ident(name)) = tokens.first() else {
            return;
        };
        let Some(body) = do_body(&tokens) else {
            return;
        };
        let mut ops = Vec::new();
        collect_ops(body, &mut ops);
        let mut occurrence = 0;
        let (mut op_count, mut deliver_count) = (0, 0);
        for (deliver, args) in &ops {
            let counter = if *deliver {
                &mut deliver_count
            } else {
                &mut op_count
            };
            let index = *counter;
            *counter += 1;
            let call = if *deliver {
                TrustCall::Deliver(index)
            } else {
                TrustCall::Op(index)
            };
            let found = if *deliver {
                recipient(args)
            } else {
                arguments(args)
            };
            for (argument, expr) in found {
                let Some((line, hash, reason)) = trusted(&expr) else {
                    continue;
                };
                self.found.push(TrustUse {
                    file: self.file.to_owned(),
                    line,
                    handler: name.to_string(),
                    call,
                    argument,
                    occurrence,
                    hash,
                    reason,
                });
                occurrence += 1;
            }
        }
    }
}

/// The tokens after `do:` (`op!` appears nowhere else).
fn do_body(tokens: &[TokenTree]) -> Option<TokenStream> {
    let start = tokens.windows(2).position(|pair| {
        matches!(&pair[0], TokenTree::Ident(i) if i == "do")
            && matches!(&pair[1], TokenTree::Punct(p) if p.as_char() == ':')
    })?;
    Some(tokens[start + 2..].iter().cloned().collect())
}

/// The argument tokens of each `op!(...)` (`false`) and `deliver(...)`
/// (`true`), in the order written (as `define_handler!` numbers them).
fn collect_ops(tokens: TokenStream, ops: &mut Vec<(bool, TokenStream)>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut i = 0;
    while i < tokens.len() {
        let call = match (&tokens[i], tokens.get(i + 1), tokens.get(i + 2)) {
            (
                TokenTree::Ident(name),
                Some(TokenTree::Punct(bang)),
                Some(TokenTree::Group(args)),
            ) if name == "op" && bang.as_char() == '!' => Some(args.stream()),
            _ => None,
        };
        if let Some(args) = call {
            ops.push((false, args));
            i += 3;
            continue;
        }
        // The rule of `define_handler!` (`mark_deliver`): a `deliver` after
        // `.` or `:` is a method or a path, not the base's.
        let after_dot = i > 0
            && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '.' || p.as_char() == ':');
        let deliver = match (&tokens[i], tokens.get(i + 1)) {
            (TokenTree::Ident(name), Some(TokenTree::Group(args)))
                if name == "deliver"
                    && !after_dot
                    && args.delimiter() == Delimiter::Parenthesis =>
            {
                Some(args.stream())
            }
            _ => None,
        };
        if let Some(args) = deliver {
            ops.push((true, args));
            i += 2;
            continue;
        }
        if let TokenTree::Group(group) = &tokens[i] {
            collect_ops(group.stream(), ops);
        }
        i += 1;
    }
}

/// The trustable arguments of one `op!`: its target, and the value of each
/// field of its input struct (`Struct { field: value, ... }`).
fn arguments(args: &TokenStream) -> Vec<(String, Vec<TokenTree>)> {
    let parts = split_commas(args);
    let mut out = Vec::new();
    if let Some(target) = parts.get(1) {
        out.push(("target".to_owned(), target.clone().into_iter().collect()));
    }
    let input: Vec<TokenTree> = parts
        .get(2)
        .map(|t| t.clone().into_iter().collect())
        .unwrap_or_default();
    let Some(TokenTree::Group(fields)) = input.last() else {
        return out;
    };
    if fields.delimiter() != Delimiter::Brace {
        return out;
    }
    for field in split_commas(&fields.stream()) {
        let tokens: Vec<TokenTree> = field.into_iter().collect();
        let (Some(TokenTree::Ident(name)), Some(TokenTree::Punct(colon))) =
            (tokens.first(), tokens.get(1))
        else {
            continue;
        };
        if colon.as_char() != ':' {
            continue;
        }
        out.push((name.to_string(), tokens[2..].to_vec()));
    }
    out
}

/// The trustable argument of one `deliver`: its recipient (`to`).
fn recipient(args: &TokenStream) -> Vec<(String, Vec<TokenTree>)> {
    split_commas(args)
        .first()
        .map(|to| vec![("to".to_owned(), to.clone().into_iter().collect())])
        .unwrap_or_default()
}

/// Splits at top-level commas (a `,` inside `<...>` of a path stays).
fn split_commas(tokens: &TokenStream) -> Vec<TokenStream> {
    let mut parts = vec![TokenStream::new()];
    let mut angle = 0i32;
    for token in tokens.clone() {
        if let TokenTree::Punct(p) = &token {
            match p.as_char() {
                '<' => angle += 1,
                '>' => angle -= 1,
                ',' if angle <= 0 => {
                    parts.push(TokenStream::new());
                    continue;
                }
                _ => {}
            }
        }
        if let Some(last) = parts.last_mut() {
            last.extend([token]);
        }
    }
    parts
}

/// `x.trust("reason")`: its line, the hash of `x` and the reason.
fn trusted(tokens: &[TokenTree]) -> Option<(usize, String, String)> {
    let [
        receiver @ ..,
        TokenTree::Punct(dot),
        TokenTree::Ident(method),
        TokenTree::Group(args),
    ] = tokens
    else {
        return None;
    };
    if dot.as_char() != '.' || method != "trust" || args.delimiter() != Delimiter::Parenthesis {
        return None;
    }
    let reason: syn::LitStr = syn::parse2(args.stream()).ok()?;
    let text = quote_tokens(&receiver.iter().cloned().collect());
    Some((method.span().start().line, expr_hash(&text), reason.value()))
}

/// The entry's hash of an expression's tokens, joined as [`quote_tokens`]
/// (and `define_handler!`) join them.
fn expr_hash(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(EXPR_DOMAIN);
    hasher.update([0]);
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex.chars().take(HASH_DIGITS).collect()
}

/// The tokens as text, one space between each: the same for the same
/// expression however it is laid out.
fn quote_tokens(tokens: &TokenStream) -> String {
    let mut out = Vec::new();
    flatten(tokens, &mut out);
    out.join(" ")
}

fn flatten(tokens: &TokenStream, out: &mut Vec<String>) {
    for token in tokens.clone() {
        match token {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                out.push(open.to_owned());
                flatten(&group.stream(), out);
                out.push(close.to_owned());
            }
            other => out.push(other.to_string()),
        }
    }
}
