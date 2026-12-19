//! What an Operation is at run time: its specification, its input as
//! values, the Objects it receives and the effects `apply` records.
//!
//! The declaration macros generate, for each Operation, a typed input struct
//! and typed handles (one per target, with only the methods its modes allow)
//! around a [`Runnable`]. The executor (in `aprumo-postgres`) works with the
//! [`Runnable`]: it resolves and locks the targets, authorizes, runs `check`
//! and `apply`, then applies the recorded [`Effect`]s, checks invariants and
//! writes. `apply` itself never touches storage.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::{Value as Json, json};

use crate::decl::{LinkMeta, OperationMeta, TypeMeta, ValueType};
use crate::money::{Currency, Money, MoneyDelta, Qty, QtyDelta};
use crate::provenance::{Authors, Provenance, Source};

/// Id of an Object inside its root (an `Id` field of an input).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u128);

/// The value of an attribute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// Text.
    Text(String),
    /// Boolean.
    Bool(bool),
    /// Integer.
    Int(i64),
    /// Money.
    Money(Money),
    /// Quantity.
    Qty(Qty),
}

impl Value {
    /// Storage form in `objects.attrs`. Integers and amounts are decimal
    /// strings, never JSON numbers (which lose precision past 2^53).
    pub fn to_json(&self) -> Json {
        match self {
            Self::Text(text) => json!(text),
            Self::Bool(b) => json!(b),
            Self::Int(n) => json!(n.to_string()),
            Self::Money(m) => {
                let (minor, currency) = m.to_storage();
                json!({ "minor": minor, "currency": currency })
            }
            Self::Qty(q) => json!(q.0.to_string()),
        }
    }

    /// Reads the storage form back as a value of type `ty`.
    pub fn from_json(json: &Json, ty: ValueType) -> Option<Self> {
        Some(match ty {
            ValueType::Text => Self::Text(json.as_str()?.to_owned()),
            ValueType::Bool => Self::Bool(json.as_bool()?),
            ValueType::Int => Self::Int(json.as_str()?.parse().ok()?),
            ValueType::Qty => Self::Qty(Qty(json.as_str()?.parse().ok()?)),
            ValueType::Money(_) | ValueType::AnyMoney => {
                let money = Money::from_storage(
                    json.get("minor")?.as_str()?,
                    json.get("currency")?.as_str()?,
                )?;
                if let ValueType::Money(code) = ty
                    && money.currency.code() != code
                {
                    return None;
                }
                Self::Money(money)
            }
        })
    }

    /// Bytes for an Event field.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.to_json().to_string().into_bytes()
    }
}

/// The value of an input field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputValue {
    /// An Object id.
    Id(u128),
    /// A list of Object ids.
    Ids(Vec<u128>),
    /// An attribute-like value.
    Value(Value),
    /// A positive amount of money (`Money+`).
    MoneyDelta(MoneyDelta),
    /// A positive quantity (`Qty+`).
    QtyDelta(QtyDelta),
    /// An optional field left out.
    Absent,
}

impl InputValue {
    /// Bytes for the Operation's Event.
    pub fn to_bytes(&self) -> Vec<u8> {
        let json = match self {
            Self::Id(id) => json!(format!("{id:032x}")),
            Self::Ids(ids) => json!(
                ids.iter()
                    .map(|id| format!("{id:032x}"))
                    .collect::<Vec<_>>()
            ),
            Self::Value(value) => value.to_json(),
            Self::MoneyDelta(delta) => {
                json!({ "minor": delta.minor().to_string(), "currency": delta.currency().code() })
            }
            Self::QtyDelta(delta) => json!(delta.get().to_string()),
            Self::Absent => Json::Null,
        };
        json.to_string().into_bytes()
    }
}

/// An Operation's input, field by field.
pub type InputValues = BTreeMap<&'static str, InputValue>;

/// An input that breaks its declared shape.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    /// A text or list above its written maximum.
    #[error("input field `{field}` is above its maximum")]
    TooLong {
        /// The field.
        field: &'static str,
    },
    /// Money in another currency than the field declares.
    #[error("input field `{field}` has the wrong currency")]
    Currency {
        /// The field.
        field: &'static str,
    },
    /// A field the Operation needs and does not have, or of another kind.
    #[error("input field `{field}` is missing or of the wrong kind")]
    Shape {
        /// The field.
        field: &'static str,
    },
}

/// Implemented by each generated input struct.
pub trait Input: Sized {
    /// The input as values, validated against its declaration (maxima,
    /// currencies).
    fn values(&self) -> Result<InputValues, InputError>;
    /// The typed input back from values.
    fn from_values(values: &InputValues) -> Result<Self, InputError>;
}

/// Kind of an input field, as declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// `Id`
    Id,
    /// `[Id] max N`
    Ids {
        /// Written maximum.
        max: u32,
    },
    /// `Text max N`
    Text {
        /// Written maximum, in characters.
        max: u32,
    },
    /// `Bool`
    Bool,
    /// `Int`
    Int,
    /// `Money(XXX)` (fixed currency) or `Money`
    Money(Option<&'static str>),
    /// `Money(XXX)+` or `Money+`
    MoneyDelta(Option<&'static str>),
    /// `Qty`
    Qty,
    /// `Qty+`
    QtyDelta,
}

/// An input field.
#[derive(Clone, Copy, Debug)]
pub struct InputField {
    /// Name.
    pub name: &'static str,
    /// Kind.
    pub kind: InputKind,
    /// `name?: ...`
    pub optional: bool,
    /// Holds personal data (the Operation's Event stores the input).
    pub personal: bool,
}

/// Checks one field's value against its declaration.
pub fn check_field(field: &InputField, value: &InputValue) -> Result<(), InputError> {
    let name = field.name;
    let fits_currency =
        |currency: Currency, fixed: Option<&str>| fixed.is_none_or(|code| currency.code() == code);
    match (field.kind, value) {
        (_, InputValue::Absent) if field.optional => Ok(()),
        (InputKind::Id, InputValue::Id(_))
        | (InputKind::Bool, InputValue::Value(Value::Bool(_)))
        | (InputKind::Int, InputValue::Value(Value::Int(_)))
        | (InputKind::Qty, InputValue::Value(Value::Qty(_)))
        | (InputKind::QtyDelta, InputValue::QtyDelta(_)) => Ok(()),
        (InputKind::Ids { max }, InputValue::Ids(ids)) => {
            if ids.len() > max as usize {
                return Err(InputError::TooLong { field: name });
            }
            Ok(())
        }
        (InputKind::Text { max }, InputValue::Value(Value::Text(text))) => {
            if text.chars().count() > max as usize {
                return Err(InputError::TooLong { field: name });
            }
            Ok(())
        }
        (InputKind::Money(fixed), InputValue::Value(Value::Money(m))) => {
            if !fits_currency(m.currency, fixed) {
                return Err(InputError::Currency { field: name });
            }
            Ok(())
        }
        (InputKind::MoneyDelta(fixed), InputValue::MoneyDelta(d)) => {
            if !fits_currency(d.currency(), fixed) {
                return Err(InputError::Currency { field: name });
            }
            Ok(())
        }
        _ => Err(InputError::Shape { field: name }),
    }
}

/// Where a target path starts.
#[derive(Clone, Copy, Debug)]
pub enum Origin {
    /// `self`
    SelfObject,
    /// `parent`
    Parent,
    /// `actor`
    Actor,
    /// `input.x` (an `Id` field)
    Input(&'static str),
    /// `root.T[attr == input.x]`
    Lookup {
        /// Type name.
        type_name: &'static str,
        /// Attribute (`unique(lookup)`).
        attr: &'static str,
        /// Input field compared with it.
        input: &'static str,
    },
    /// `input.xs[] in root.T max N`
    List {
        /// Type name.
        type_name: &'static str,
        /// Input field (an `[Id]`).
        input: &'static str,
        /// Written maximum.
        max: u32,
    },
}

/// A step of a target path.
#[derive(Clone, Copy, Debug)]
pub enum PathStep {
    /// `.parent`
    Parent,
    /// `.children(T)`, by type name.
    Children(&'static str),
    /// `.links(L)`: the Objects at `to` of the Links `L` from here.
    Links(&'static LinkMeta),
    /// `.to`: no-op after `.links(L)`.
    To,
}

/// A mode a target is used with.
#[derive(Clone, Copy, Debug)]
pub enum Mode {
    /// `read` (implies `reference`).
    Read,
    /// `reference`
    Reference,
    /// `create`: the target is the new Object's parent.
    Create,
    /// `link(L)`: create Link `L` from `self` to the target.
    Link(&'static LinkMeta),
    /// `unlink(L)`: remove Link `L` from `self` to the target.
    Unlink(&'static LinkMeta),
    /// A named write: an action of the target's type.
    Action {
        /// Type name of the target.
        type_name: &'static str,
        /// Action name.
        action: &'static str,
    },
    /// A named write through an Operation of the target's type.
    Operation(&'static Runnable),
}

/// The mode of a named write: the Operation when `run` is one, the action
/// otherwise (generated code passes `Write::RUNNABLE`).
pub const fn write_mode(
    run: Option<&'static Runnable>,
    type_name: &'static str,
    action: &'static str,
) -> Mode {
    match run {
        Some(run) => Mode::Operation(run),
        None => Mode::Action { type_name, action },
    }
}

/// Whether `run` can be written through another Operation: it acts on an
/// existing `self` only, with no targets of its own and no creation.
pub const fn nestable(run: Option<&'static Runnable>) -> bool {
    match run {
        Some(run) => run.targets.is_empty() && !run.creates,
        None => true,
    }
}

/// A target of `uses`.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// Name (`src`).
    pub name: &'static str,
    /// Type name the path reaches, when it names one.
    pub type_name: Option<&'static str>,
    /// Where the path starts.
    pub origin: Origin,
    /// Steps after the origin.
    pub steps: &'static [PathStep],
    /// Modes.
    pub modes: &'static [Mode],
}

impl Target {
    /// Whether the target is read (and so may be told apart from missing).
    pub fn has_read(&self) -> bool {
        self.modes.iter().any(|m| matches!(m, Mode::Read))
    }
}

/// An Operation as the executor runs it.
#[derive(Clone, Copy, Debug)]
pub struct Runnable {
    /// Metadata (name, group, sensitive, Links).
    pub meta: OperationMeta,
    /// Type `self` is (and, with `creates`, the new Object's type).
    pub self_type: &'static TypeMeta,
    /// `creates: true`.
    pub creates: bool,
    /// Input fields.
    pub input: &'static [InputField],
    /// Targets, in `uses` order.
    pub targets: &'static [Target],
    /// `check`, if declared.
    pub check: Option<fn(&ApplyContext<'_>) -> bool>,
    /// `apply`.
    pub apply: fn(&ApplyContext<'_>),
    /// Its HTTP route under `/r/{root}` (`/account/{id}/deposit`,
    /// `/transfer/make`, or the path written in `expose: http(path: ...)`),
    /// or `None` with `expose: none`.
    pub route: Option<&'static str>,
}

/// Implemented by each generated Operation marker (`TransferMake`).
pub trait Operation {
    /// Its typed input.
    type Input: Input;
    /// The Operation.
    const RUN: Runnable;
}

/// An Object as loaded for an Operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// Id inside the root.
    pub id: u128,
    /// Attributes.
    pub attrs: BTreeMap<String, Value>,
    /// The provenance of each attribute's last write (design §4). An
    /// attribute missing here is untrusted ([`Loaded::provenance_of`]).
    pub provenance: BTreeMap<String, Provenance>,
}

impl Loaded {
    /// An Object with no provenance kept: every attribute untrusted.
    pub fn new(id: u128, attrs: BTreeMap<String, Value>) -> Self {
        Self {
            id,
            attrs,
            provenance: BTreeMap::new(),
        }
    }

    /// The provenance of `attr`: [`Provenance::unknown`] when not kept.
    pub fn provenance_of(&self, attr: &str) -> Provenance {
        self.provenance
            .get(attr)
            .cloned()
            .unwrap_or_else(Provenance::unknown)
    }

    /// The authors of `attr` ([`Authors::Many`] when not kept).
    pub fn authors_of(&self, attr: &str) -> Authors {
        self.provenance
            .get(attr)
            .map_or(Authors::Many, |p| p.authors.clone())
    }

    /// `attr` with its authors, if stored as a `T` (what the getters of
    /// `view().with_authors()` return). A setter given it claims this
    /// Object's `attr`: the executor records the authors it loaded for
    /// it, and only when the value written is the one it loaded (a
    /// `Loaded` made up by the app claims nothing it can use).
    pub fn authored<T: crate::provenance::Stored>(
        &self,
        attr: &'static str,
    ) -> Option<crate::provenance::Authored<T>> {
        let value = T::from_stored(self.attrs.get(attr)?)?;
        Some(crate::provenance::Authored::read(
            value,
            self.authors_of(attr),
            self.id,
            attr,
        ))
    }
}

/// A positive delta an action applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delta {
    /// `Money+`
    Money(MoneyDelta),
    /// `Qty+`
    Qty(QtyDelta),
}

/// What `apply` asks for. Nothing happens until the executor applies it.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Apply action `action` of the Object's type to Object `object`.
    Action {
        /// Object.
        object: u128,
        /// Action name.
        action: &'static str,
        /// Delta.
        delta: Delta,
        /// Where the delta came from.
        source: Source,
    },
    /// Run Operation `run` on Object `object` with `input`.
    Nested {
        /// Object (its `self`).
        object: u128,
        /// The Operation.
        run: &'static Runnable,
        /// Its input.
        input: InputValues,
    },
    /// Set an attribute of `self`.
    Set {
        /// Attribute.
        attr: &'static str,
        /// New value.
        value: Value,
        /// Where the value came from.
        source: Source,
    },
    /// Create Link `link` from `self` to `to`.
    Link {
        /// The Link.
        link: &'static LinkMeta,
        /// Its `to` Object.
        to: u128,
    },
    /// Remove Link `link` from `self` to `to`.
    Unlink {
        /// The Link.
        link: &'static LinkMeta,
        /// Its `to` Object.
        to: u128,
    },
}

/// Why `apply` could not record what it asked for.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    /// The input did not convert back to its typed form.
    #[error(transparent)]
    Input(#[from] InputError),
    /// `available(n)` on an action that does not declare `reveals`, or above
    /// its maximum.
    #[error("availability of `{action}` cannot be asked for that amount")]
    NotRevealed {
        /// The action.
        action: &'static str,
    },
    /// `self.set` of an attribute the type does not have, or of another type.
    #[error("`{attr}` cannot be set to that value")]
    BadSet {
        /// The attribute.
        attr: &'static str,
    },
    /// A target the executor did not provide (a bug, never a user error).
    #[error("target `{target}` is missing")]
    MissingTarget {
        /// The target.
        target: &'static str,
    },
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<i64> for Value {
    fn from(n: i64) -> Self {
        Self::Int(n)
    }
}

impl From<Money> for Value {
    fn from(m: Money) -> Self {
        Self::Money(m)
    }
}

impl From<Qty> for Value {
    fn from(q: Qty) -> Self {
        Self::Qty(q)
    }
}

/// Whether `value` fits an attribute of type `ty`.
pub fn fits(value: &Value, ty: ValueType) -> bool {
    match (value, ty) {
        (Value::Text(_), ValueType::Text)
        | (Value::Bool(_), ValueType::Bool)
        | (Value::Int(_), ValueType::Int)
        | (Value::Qty(_), ValueType::Qty)
        | (Value::Money(_), ValueType::AnyMoney) => true,
        (Value::Money(m), ValueType::Money(code)) => m.currency.code() == code,
        _ => false,
    }
}

/// Records a typed setter's write (`set_frozen(true)`) after checking the
/// value against the attribute (a currency, for `Money(XXX)`), with where
/// the value came from (see [`crate::provenance`]).
pub fn set(ty: &TypeMeta, recorder: &Recorder, attr: &'static str, value: Value, source: Source) {
    let Some(meta) = ty.attrs.iter().find(|a| a.name == attr) else {
        recorder.fail(ApplyError::BadSet { attr });
        return;
    };
    if !fits(&value, meta.ty) {
        recorder.fail(ApplyError::BadSet { attr });
        return;
    }
    recorder.push(Effect::Set {
        attr: meta.name,
        value,
        source,
    });
}

/// Records the effect of a named write, or its error.
pub fn record(recorder: &Recorder, effect: Result<Effect, ApplyError>) {
    match effect {
        Ok(effect) => recorder.push(effect),
        Err(error) => recorder.fail(error),
    }
}

/// Records the effects `apply` asks for.
#[derive(Debug, Default)]
pub struct Recorder {
    effects: RefCell<Vec<Effect>>,
    error: RefCell<Option<ApplyError>>,
}

impl Recorder {
    /// Records an effect.
    pub fn push(&self, effect: Effect) {
        self.effects.borrow_mut().push(effect);
    }

    /// Records the first error; later ones are dropped.
    pub fn fail(&self, error: ApplyError) {
        let mut slot = self.error.borrow_mut();
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    /// The effects, or the first error.
    pub fn finish(self) -> Result<Vec<Effect>, ApplyError> {
        match self.error.into_inner() {
            Some(error) => Err(error),
            None => Ok(self.effects.into_inner()),
        }
    }
}

/// What `check` and `apply` receive, before the generated code wraps it in
/// typed handles.
///
/// They receive only what the declaration lets them read, whether the
/// Operation came from `define_operation!` or was written by hand: `this`
/// has no attributes, a target without `read` has only the attribute a
/// `reveals` of its modes answers for, and an Operation written through
/// another has no attributes at all.
#[derive(Debug)]
pub struct ApplyContext<'a> {
    /// `self` (new, with `creates`): its id, never its attributes. Reading
    /// them takes a target `self => read` in `uses`, which hands `self`
    /// among [`ApplyContext::targets`].
    pub this: &'a Loaded,
    /// The input.
    pub input: &'a InputValues,
    /// The Objects of each target, in `uses` order: all their attributes
    /// with `read`; without it, only the attribute a declared `reveals` of
    /// the target's modes answers for (`available(n)`), and only on a row
    /// of the type that names the action.
    pub targets: &'a [Vec<Loaded>],
    /// Where effects go.
    pub recorder: &'a Recorder,
}

/// Implemented by `define_type!`: a read-only view of a loaded Object with
/// one getter per attribute. Handles only hand it out with `read`.
pub trait Viewable {
    /// The view.
    type View<'a>;
    /// A view of `object`.
    fn view(object: &Loaded) -> Self::View<'_>;
}

/// A type whose attributes `self` can set, through setters generated by
/// `define_type!` (one `set_<attr>` per attribute, typed). `Op` is the
/// Operation that sets them: the setter of an `access` attribute exists only
/// for an Operation that declares it in `writes_access`.
pub trait Settable {
    /// The setters, for Operation `Op`.
    type Set<'a, Op>;
    /// Setters recording into `recorder`.
    fn setter<Op>(recorder: &Recorder) -> Self::Set<'_, Op>;
}

/// The marker of attribute `K` (its [`crate::decl::name_key`]) of a type:
/// what [`WritesAccess`] names. `define_type!` implements it for every
/// attribute.
#[doc(hidden)]
pub trait AttrMarker<const K: u64> {
    /// The marker (`Account_frozen`).
    type Marker;
}

/// Operation `Self` declares `writes_access` for the `access` attribute
/// whose marker is `A` (plan 0.4, RV4-1). `define_operation!` implements it;
/// the setter of an `access` attribute requires it (through the trait
/// `define_type!` writes for that attribute, whose error names the
/// attribute and the type), so a setter the Operation does not declare does
/// not compile. Sealed by convention only (a macro expanding in the app's
/// crate implements it, so the app could too): the executor refuses any
/// `access` write `writes_access` does not cover regardless, for a
/// hand-written [`Runnable`] as well.
#[diagnostic::on_unimplemented(
    message = "operation `{Self}` sets `{A}`, an `access` attribute, without declaring it",
    label = "`{A}` is an `access` attribute",
    note = "add it to `writes_access: [...]` in the `define_operation!` of `{Self}`"
)]
pub trait WritesAccess<A>: __sealed::Declared<A> {}

#[doc(hidden)]
pub mod __sealed {
    /// Implemented by `define_operation!`, with [`super::WritesAccess`]
    /// (sealed by convention; the executor refuses regardless).
    pub trait Declared<A> {}
}

/// Whether `action` of `ty` may run `n` without breaking an invariant: the
/// only answer an actor without `read` gets (`reveals availability`).
pub fn available(
    ty: &TypeMeta,
    object: &Loaded,
    action: &'static str,
    n: Delta,
) -> Result<bool, ApplyError> {
    let Some(meta) = ty.actions.iter().find(|a| a.name == action) else {
        return Err(ApplyError::NotRevealed { action });
    };
    let amount = match n {
        Delta::Money(d) => i128::from(d.minor()),
        Delta::Qty(d) => i128::from(d.get()),
    };
    let Some(max) = meta.reveals_max else {
        return Err(ApplyError::NotRevealed { action });
    };
    if amount > i128::from(max) {
        return Err(ApplyError::NotRevealed { action });
    }
    let current = match object.attrs.get(meta.attr) {
        Some(Value::Money(m)) => m.minor,
        Some(Value::Qty(q)) => q.0,
        _ => return Err(ApplyError::NotRevealed { action }),
    };
    let after = match meta.direction {
        crate::decl::Direction::Up => current.checked_add(amount),
        crate::decl::Direction::Down => current.checked_sub(amount),
    };
    let Some(after) = after else {
        return Ok(false);
    };
    Ok(ty
        .invariants
        .iter()
        .filter(|i| i.attr == meta.attr)
        .all(|i| crate::decl::holds(i, after)))
}
