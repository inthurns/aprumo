//! `define_calendar!` (design §5, plan 0.3 D5).
//!
//! ```text
//! define_calendar! { br, weekend: [sat, sun], holidays: "calendars/br.txt", tz: "America/Sao_Paulo" }
//! ```
//!
//! Generates the calendar marker (`br`, a [`Calendar`]). Every field is
//! required. Checked here: each weekend day is one of `mon` ... `sun`, once.
//! Checked when the app compiles, by `calendar_problem`: at least one
//! business day, a zone name that can be one, and a holidays file (read
//! with `include_str!`, relative to the file that declares the calendar)
//! of one `YYYY-MM-DD` per line, in increasing order.
//!
//! [`Calendar`]: ::aprumo::schedule::Calendar

use proc_macro2::TokenStream;
use quote::{quote, quote_spanned};
use syn::parse::ParseStream;
use syn::{Ident, LitStr, Token};

use crate::common::{entries, ident_list, parse_with};

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
    let (name, body) = parse_with(input, |input: ParseStream<'_>| {
        let name: Ident = input.parse()?;
        input.parse::<Token![,]>()?;
        Ok((name, entries(input)?))
    })?;
    if name.to_string().to_ascii_lowercase().starts_with("__aprumo") {
        return Err(syn::Error::new(
            name.span(),
            "names starting with `__aprumo` are reserved",
        ));
    }
    let (mut weekend, mut holidays, mut zone) = (None, None, None);
    for (key, value) in body {
        match key.to_string().as_str() {
            "weekend" => weekend = Some(weekend_mask(&value, &name)?),
            "holidays" => holidays = Some(syn::parse2::<LitStr>(value)?),
            "tz" => zone = Some(syn::parse2::<LitStr>(value)?),
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{other}` is not a field of define_calendar! (weekend, holidays, tz)"
                    ),
                ));
            }
        }
    }
    let missing = |what: &str| {
        syn::Error::new(
            name.span(),
            format!("calendar `{name}` needs `{what}` (every field is written: no default)"),
        )
    };
    let Some(weekend) = weekend else {
        return Err(missing("weekend: [sat, sun]"));
    };
    let Some(holidays) = holidays else {
        return Err(missing(
            "holidays: \"<file>\" (one YYYY-MM-DD per line; the file may be empty)",
        ));
    };
    let Some(zone) = zone else {
        return Err(missing("tz: \"<IANA zone>\""));
    };
    let name_text = name.to_string();
    let doc = format!("Calendar `{name_text}`, declared with `define_calendar!`.");
    // Relative to the file that declares the calendar, as `include_str!`
    // always is: the span of the path written there.
    let file = quote_spanned!(holidays.span()=> include_str!(#holidays));
    Ok(quote! {
        #[doc = #doc]
        #[allow(non_camel_case_types)]
        pub struct #name;

        impl ::aprumo::schedule::Calendar for #name {
            const META: ::aprumo::schedule::CalendarMeta = ::aprumo::schedule::CalendarMeta {
                name: #name_text,
                path: concat!(module_path!(), "::", #name_text),
                weekend: #weekend,
                holidays: #file,
                zone: #zone,
            };
        }

        const _: () = if let Some(message) =
            ::aprumo::schedule::calendar_problem(&<#name as ::aprumo::schedule::Calendar>::META)
        {
            panic!("{}", message.as_str());
        };
    })
}

/// `[sat, sun]` → the bit set (Monday is bit 0).
fn weekend_mask(value: &TokenStream, calendar: &Ident) -> syn::Result<u8> {
    let days = ident_list(value, "`weekend: [sat, sun]` (may be `[]`)")?;
    let mut mask = 0u8;
    for day in days {
        let text = day.to_string();
        let Some(index) = DAYS.iter().position(|d| *d == text) else {
            return Err(syn::Error::new(
                day.span(),
                format!(
                    "calendar `{calendar}`: `{text}` is not a day of the week; write mon, tue, wed, thu, fri, sat or sun"
                ),
            ));
        };
        let bit = 1u8 << index;
        if mask & bit != 0 {
            return Err(syn::Error::new(
                day.span(),
                format!("calendar `{calendar}`: `{text}` is written twice in `weekend`"),
            ));
        }
        mask |= bit;
    }
    Ok(mask)
}
