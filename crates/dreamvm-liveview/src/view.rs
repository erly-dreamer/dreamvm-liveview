//! Callback results and contexts for a view running on its Phoenix process.

use std::borrow::Borrow;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::{
    Assigns, Dynamic, Field, InternalRoute, Limits, LiveEvent, MapValueRef, Payload,
    ProjectionBudget, StreamKey, StreamRow, Template, Value, ViewError,
};
use dreamvm::__private::imports::{
    AsyncProcessImportHost, BeamModuleImportDeclaration, DetachedTermSlab, ImportArgBuilder,
    ImportArgPack, ImportArgumentEncoder, ImportReply, PrepareProcessImportHost,
};
use dreamvm::__private::nif::core_codec::EvalArgs;
use dreamvm::bif::{BeamRaised, BifAsyncCtx, BifCallError};
use dreamvm::codec::{Decode, Encode};
use dreamvm::imports::ImportError;
use dreamvm::messaging::Request;
use dreamvm::prelude::Atom;
use dreamvm::process::{Mfa, NoMessage, Pid, ProcessDest};
use dreamvm::resources::ResourceOwner;

/// Ordered flash operations applied before navigation in `dreamvm_liveview_adapter.ex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlashOp {
    /// Set a flash key to a message.
    Put(String, String),
    /// Clear all flash entries.
    ClearAll,
    /// Clear a single flash key.
    ClearKey(String),
}

/// Where and how stream methods place rows on the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInsert {
    /// Client index for new rows: `-1` (the default) appends, `0` prepends.
    pub at: i64,
    /// Rows the client keeps after inserting. `None` keeps every row.
    pub limit: Option<i64>,
    /// Only update rows already on the client; never insert new ones.
    pub update_only: bool,
}

impl Default for StreamInsert {
    fn default() -> Self {
        Self {
            at: -1,
            limit: None,
            update_only: false,
        }
    }
}

impl StreamInsert {
    /// Append rows at the end of the client list (default).
    #[must_use]
    pub fn append() -> Self {
        Self::default()
    }

    /// Prepend rows at the start of the client list.
    #[must_use]
    pub fn prepend() -> Self {
        Self {
            at: 0,
            ..Self::default()
        }
    }

    /// Keep at most `limit` rows on the client after inserting.
    /// A negative limit trims from the opposite end.
    #[must_use]
    pub fn with_limit(mut self, limit: i64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Only update existing rows; never insert new ones.
    #[must_use]
    pub fn update_only(mut self) -> Self {
        self.update_only = true;
        self
    }
}

#[derive(Debug)]
pub(crate) enum StreamOp {
    Stream {
        name: &'static str,
        fingerprint: u64,
        rows: Vec<(String, Vec<Dynamic>)>,
        insert: StreamInsert,
        reset: bool,
    },
    Insert {
        name: &'static str,
        fingerprint: u64,
        dom_id: String,
        row: Vec<Dynamic>,
        insert: StreamInsert,
    },
    Delete {
        name: &'static str,
        dom_id: String,
    },
}

/// Optional acknowledgement of a client event.
#[derive(Debug)]
pub enum EventOutcome {
    /// No client reply.
    NoReply,
    /// String-keyed bounded payload pairs. Each value may be a scalar, record,
    /// tuple, or bounded list. Only [`LiveView::handle_event`] may reply.
    Reply(Vec<(String, Value)>),
}

/// Ordered outgoing effects, published only with a successful Ready result.
#[derive(Default, Debug)]
pub struct ViewEffects {
    pub(crate) pushes: Vec<(String, Vec<(String, Value)>)>,
    pub(crate) flash_ops: Vec<FlashOp>,
    pub(crate) streams: Vec<StreamOp>,
    pub(crate) navigation: Option<Navigation>,
    pub(crate) discarded_flash_cost: (usize, usize),
    pub(crate) budget: ProjectionBudget,
}

#[derive(Debug)]
pub(crate) enum Navigation {
    Patch(InternalRoute, bool),
    Navigate(InternalRoute, bool),
}

/// A payload value that can borrow string data until it passes admission.
#[doc(hidden)]
pub enum PayloadValue<'a> {
    /// An already owned value.
    Owned(Value),
    /// UTF-8 data to copy only after admission.
    Text(&'a str),
}

impl From<Value> for PayloadValue<'_> {
    fn from(value: Value) -> Self {
        Self::Owned(value)
    }
}

impl<'a> From<&'a str> for PayloadValue<'a> {
    fn from(value: &'a str) -> Self {
        Self::Text(value)
    }
}

impl<'a> From<&'a String> for PayloadValue<'a> {
    fn from(value: &'a String) -> Self {
        Self::Text(value)
    }
}

impl<'a, T: Into<Self>> From<Option<T>> for PayloadValue<'a> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Owned(Value::Nil), Into::into)
    }
}

macro_rules! owned_payload_values {
    ($($ty:ty),* $(,)?) => {
        $(impl From<$ty> for PayloadValue<'_> {
            fn from(value: $ty) -> Self {
                Self::Owned(Value::from(value))
            }
        })*
    };
}

owned_payload_values!(
    String, bool, f64, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize
);

/// A heterogeneous payload produced by [`crate::payload!`].
#[doc(hidden)]
pub struct PayloadEntries<'a, K, const N: usize>(pub [(K, PayloadValue<'a>); N]);

/// Conversion used by client event and reply builders.
#[doc(hidden)]
pub trait IntoEventPayload<Kind> {
    /// Admit and collect entries into the outgoing payload.
    ///
    /// # Errors
    /// Returns an admission or allocation error.
    fn collect(self, budget: &ProjectionBudget) -> Result<Vec<(String, Value)>, ViewError>;
}

impl<I, K, V> IntoEventPayload<()> for I
where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: Into<Value>,
{
    fn collect(self, budget: &ProjectionBudget) -> Result<Vec<(String, Value)>, ViewError> {
        collect_pairs(self, budget, |value, budget| {
            let value = value.into();
            crate::dispatch::admit_value(&value, budget)?;
            Ok(value)
        })
    }
}

/// Marker selecting the borrowed payload conversion.
#[doc(hidden)]
pub struct BorrowedPayload;

impl<K: AsRef<str>, const N: usize> IntoEventPayload<BorrowedPayload> for PayloadEntries<'_, K, N> {
    fn collect(self, budget: &ProjectionBudget) -> Result<Vec<(String, Value)>, ViewError> {
        collect_pairs(self.0, budget, |value, budget| match value {
            PayloadValue::Owned(value) => {
                crate::dispatch::admit_value(&value, budget)?;
                Ok(value)
            }
            PayloadValue::Text(text) => {
                budget.nodes(1)?;
                crate::dispatch::admit_text(text, budget)?;
                Ok(Value::Text(text.to_owned()))
            }
        })
    }
}

fn collect_pairs<K: AsRef<str>, V>(
    payload: impl IntoIterator<Item = (K, V)>,
    budget: &ProjectionBudget,
    mut admit: impl FnMut(V, &ProjectionBudget) -> Result<Value, ViewError>,
) -> Result<Vec<(String, Value)>, ViewError> {
    budget.nested(|| {
        let mut pairs = Vec::new();
        for (key, value) in payload {
            let key = key.as_ref();
            budget.nodes(3)?;
            crate::dispatch::admit_text(key, budget)?;
            let value = admit(value, budget)?;
            pairs
                .try_reserve(1)
                .map_err(|_| ViewError::allocation_refused())?;
            pairs.push((key.to_owned(), value));
        }
        Ok(pairs)
    })
}

fn collect_record(
    record: &impl Field,
    budget: &ProjectionBudget,
) -> Result<Vec<(String, Value)>, ViewError> {
    let Value::Record(fields) = record.write(budget)? else {
        return Err(ViewError::invalid_field());
    };
    budget.nested(|| {
        let mut pairs = Vec::new();
        for (key, value) in fields {
            budget.nodes(3)?;
            crate::dispatch::admit_text(key, budget)?;
            pairs
                .try_reserve(1)
                .map_err(|_| ViewError::allocation_refused())?;
            pairs.push((key.to_owned(), value));
        }
        Ok(pairs)
    })
}

impl ViewEffects {
    /// Start an effect queue with the supplied limits, bounded by the host ceilings.
    #[must_use]
    pub fn with_limits(limits: Limits) -> Self {
        Self {
            budget: ProjectionBudget::new(limits.under_host_ceiling()),
            ..Self::default()
        }
    }

    /// Queue an event with admission before allocating its collected payload.
    ///
    /// A later duplicate payload key overwrites an earlier one when the
    /// companion adapter builds the client map.
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before collecting excess payload data.
    ///
    /// Admission charges already applied to this value's staging budget remain
    /// applied when an error is returned and no message is queued, so later
    /// operations on the same `ViewEffects` share the reduced remaining budget.
    pub fn push_event<K>(
        &mut self,
        name: impl AsRef<str>,
        payload: impl IntoEventPayload<K>,
    ) -> Result<(), ViewError> {
        self.queue_push(name.as_ref(), |budget| payload.collect(budget))
    }

    /// Queue a client event whose payload is a named `Field` record.
    ///
    /// # Errors
    /// Returns an admission error or a field error when the payload is not a record.
    pub fn push_event_record(
        &mut self,
        name: impl AsRef<str>,
        record: &impl Field,
    ) -> Result<(), ViewError> {
        self.queue_push(name.as_ref(), |budget| collect_record(record, budget))
    }

    fn queue_push(
        &mut self,
        name: &str,
        collect: impl FnOnce(&ProjectionBudget) -> Result<Vec<(String, Value)>, ViewError>,
    ) -> Result<(), ViewError> {
        self.budget.nodes(2)?;
        crate::dispatch::admit_text(name, &self.budget)?;
        let pairs = collect(&self.budget)?;
        self.pushes
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.pushes.push((name.to_owned(), pairs));
        Ok(())
    }

    /// Queue a Phoenix flash message, applied with `Phoenix.LiveView.put_flash/3`
    /// before any navigation so it survives `push_navigate`.
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn put_flash(
        &mut self,
        kind: impl AsRef<str>,
        message: impl AsRef<str>,
    ) -> Result<(), ViewError> {
        let (kind, message) = (kind.as_ref(), message.as_ref());
        self.budget.nodes(crate::dispatch::FLASH_PUT_NODES)?;
        crate::dispatch::admit_text(kind, &self.budget)?;
        crate::dispatch::admit_text(message, &self.budget)?;
        self.flash_ops
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.flash_ops
            .push(FlashOp::Put(kind.to_owned(), message.to_owned()));
        Ok(())
    }

    /// Clear all flash entries. Replaces prior queued flash operations in this
    /// turn with a single `ClearAll`, retaining the already-spent budget.
    ///
    /// # Errors
    /// Returns a typed size/work limit if the budget is exhausted.
    pub fn clear_flash(&mut self) -> Result<(), ViewError> {
        self.budget.nodes(crate::dispatch::FLASH_CLEAR_NODES)?;
        for op in &self.flash_ops {
            let (n, b) = crate::dispatch::flash_op_cost(op);
            self.discarded_flash_cost.0 += n;
            self.discarded_flash_cost.1 += b;
        }
        self.flash_ops.clear();
        self.flash_ops
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.flash_ops.push(FlashOp::ClearAll);
        Ok(())
    }

    /// Clear a single flash key.
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn clear_flash_key(&mut self, kind: impl AsRef<str>) -> Result<(), ViewError> {
        let kind = kind.as_ref();
        self.budget.nodes(crate::dispatch::FLASH_CLEAR_KEY_NODES)?;
        crate::dispatch::admit_text(kind, &self.budget)?;
        self.flash_ops
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.flash_ops.push(FlashOp::ClearKey(kind.to_owned()));
        Ok(())
    }

    /// Select one local live patch; a second navigation is refused.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::MultipleNavigation`] if this result already selected navigation.
    pub fn push_patch(&mut self, to: InternalRoute, replace: bool) -> Result<(), ViewError> {
        self.navigate(Navigation::Patch(to, replace))
    }

    /// Select one live navigation; a second navigation is refused.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::MultipleNavigation`] if this result already selected navigation.
    pub fn push_navigate(&mut self, to: InternalRoute, replace: bool) -> Result<(), ViewError> {
        self.navigate(Navigation::Navigate(to, replace))
    }

    fn navigate(&mut self, navigation: Navigation) -> Result<(), ViewError> {
        if self.navigation.is_some() {
            return Err(ViewError::multiple_navigation());
        }
        self.navigation = Some(navigation);
        Ok(())
    }

    /// Queue rows for the [`LiveStream`](crate::LiveStream) field identified by `key`.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::InvalidField`] for an empty name, `insert.at < -1`,
    /// a typed size/work limit, a row render error, or
    /// [`crate::ViewErrorKind::AllocationRefused`].
    pub fn stream<R: StreamRow>(
        &mut self,
        key: StreamKey<R>,
        rows: impl IntoIterator<Item = (impl AsRef<str>, R)>,
        insert: StreamInsert,
    ) -> Result<(), ViewError> {
        self.queue_stream(key.name(), rows, insert, false)
    }

    /// Queue rows with `reset: true`: the client removes every row of stream
    /// `key` before inserting `rows`. See [`ViewEffects::stream`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream`].
    pub fn stream_reset<R: StreamRow>(
        &mut self,
        key: StreamKey<R>,
        rows: impl IntoIterator<Item = (impl AsRef<str>, R)>,
        insert: StreamInsert,
    ) -> Result<(), ViewError> {
        self.queue_stream(key.name(), rows, insert, true)
    }

    /// Insert or update one stream row. See [`ViewEffects::stream`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream`].
    pub fn stream_insert<R: StreamRow>(
        &mut self,
        key: StreamKey<R>,
        dom_id: impl AsRef<str>,
        row: R,
        insert: StreamInsert,
    ) -> Result<(), ViewError> {
        if insert.at < -1 {
            return Err(ViewError::invalid_field());
        }
        let b = &self.budget;
        b.nodes(crate::dispatch::STREAM_INSERT_NODES + insert_option_nodes(insert, false))?;
        let name = key.name();
        admit_stream_name(name, b)?;
        let dom_id = copy_dom_id(dom_id.as_ref(), b)?;
        let template = R::TEMPLATE;
        let _ = const { R::TEMPLATE.require_stream_id() };
        let row = b.nested(|| crate::render::prepare_dynamics(template, &row, b, false))?;
        self.streams
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.streams.push(StreamOp::Insert {
            name,
            fingerprint: template.fingerprint,
            dom_id,
            row,
            insert,
        });
        Ok(())
    }

    /// Reset stream `key` with an empty row list, clearing all rows on the
    /// client.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::InvalidField`] for an invalid name, a typed
    /// size/work limit, or [`crate::ViewErrorKind::AllocationRefused`].
    pub fn stream_clear<R: StreamRow>(&mut self, key: StreamKey<R>) -> Result<(), ViewError> {
        self.queue_stream(
            key.name(),
            [] as [(&str, R); 0],
            StreamInsert::default(),
            true,
        )
    }

    /// Remove the row with `dom_id` from stream `key` on the client.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::InvalidField`] for an invalid name or empty
    /// `dom_id`, a typed size/work limit, or [`crate::ViewErrorKind::AllocationRefused`].
    pub fn stream_delete_by_dom_id<R: StreamRow>(
        &mut self,
        key: StreamKey<R>,
        dom_id: impl AsRef<str>,
    ) -> Result<(), ViewError> {
        let b = &self.budget;
        b.nodes(crate::dispatch::STREAM_DELETE_NODES)?;
        let name = key.name();
        admit_stream_name(name, b)?;
        let dom_id = copy_dom_id(dom_id.as_ref(), b)?;
        self.streams
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.streams.push(StreamOp::Delete { name, dom_id });
        Ok(())
    }

    fn queue_stream<R: StreamRow>(
        &mut self,
        name: &'static str,
        rows: impl IntoIterator<Item = (impl AsRef<str>, R)>,
        insert: StreamInsert,
        reset: bool,
    ) -> Result<(), ViewError> {
        if insert.at < -1 {
            return Err(ViewError::invalid_field());
        }
        let b = &self.budget;
        b.nodes(crate::dispatch::STREAM_NODES + insert_option_nodes(insert, reset))?;
        admit_stream_name(name, b)?;
        let template = R::TEMPLATE;
        let _ = const { R::TEMPLATE.require_stream_id() };
        let mut prepared = Vec::new();
        for (dom_id, row) in rows {
            if prepared.len() == b.row_limit() {
                return Err(ViewError::limit("rows", b.row_limit()));
            }
            b.nodes(crate::dispatch::STREAM_ROW_NODES)?;
            let dom_id = copy_dom_id(dom_id.as_ref(), b)?;
            let row = crate::render::prepare_dynamics(template, &row, b, false)?;
            prepared
                .try_reserve(1)
                .map_err(|_| ViewError::allocation_refused())?;
            prepared.push((dom_id, row));
        }
        let rows = prepared;
        self.streams
            .try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        self.streams.push(StreamOp::Stream {
            name,
            fingerprint: template.fingerprint,
            rows,
            insert,
            reset,
        });
        Ok(())
    }
}

pub(crate) fn insert_option_nodes(insert: StreamInsert, reset: bool) -> usize {
    let options = [
        insert.at != -1,
        insert.limit.is_some(),
        insert.update_only,
        reset,
    ];
    4 * options.into_iter().filter(|set| *set).count()
}

/// Maximum byte length for a stream row's DOM ID.
pub const MAX_STREAM_DOM_ID_BYTES: usize = 65_536;

pub(crate) fn admit_stream_name(name: &str, b: &ProjectionBudget) -> Result<(), ViewError> {
    if name.is_empty()
        || name.starts_with("__")
        || name.chars().count() > 255
        || name.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ViewError::invalid_field());
    }
    b.bytes(name.len())
}

fn copy_dom_id(dom_id: &str, b: &ProjectionBudget) -> Result<String, ViewError> {
    if dom_id.is_empty()
        || dom_id.len() > MAX_STREAM_DOM_ID_BYTES
        || dom_id.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ViewError::invalid_field());
    }
    crate::dispatch::admit_text(dom_id, b)?;
    let mut copy = String::new();
    copy.try_reserve(dom_id.len())
        .map_err(|_| ViewError::allocation_refused())?;
    copy.push_str(dom_id);
    Ok(copy)
}

/// Final callback result. Phoenix sees nothing until the callback returns it.
#[derive(Debug)]
pub struct ViewReady<A> {
    /// Complete typed application assigns; Phoenix compares assigned values.
    pub assigns: A,
    /// Event acknowledgement, permitted only from [`LiveView::handle_event`].
    pub event_reply: EventOutcome,
    /// Ordered framework effects.
    pub effects: ViewEffects,
}

impl<A> ViewReady<A> {
    /// Ready with no acknowledgement or outgoing effects.
    pub fn new(assigns: A) -> Self {
        Self::with_limits(assigns, Limits::default())
    }

    /// Start a result with an explicit effect staging budget.
    pub fn with_limits(assigns: A, limits: Limits) -> Self {
        Self {
            assigns,
            event_reply: EventOutcome::NoReply,
            effects: ViewEffects::with_limits(limits),
        }
    }

    /// Set the event acknowledgement with eager budget admission, replacing
    /// any earlier acknowledgement from this builder. When the companion
    /// adapter builds the client map, a later duplicate key overwrites an
    /// earlier one.
    ///
    /// # Errors
    /// Returns a typed size/work limit, [`crate::ViewErrorKind::InvalidField`], or [`crate::ViewErrorKind::AllocationRefused`]
    /// before collecting excess payload data.
    pub fn reply<K>(mut self, payload: impl IntoEventPayload<K>) -> Result<Self, ViewError> {
        let pairs = payload.collect(&self.effects.budget)?;
        self.event_reply = EventOutcome::Reply(pairs);
        Ok(self)
    }

    /// Queue an outgoing event; limits fail before collecting an oversized iterator.
    ///
    /// # Errors
    /// Returns a typed size/work limit, [`crate::ViewErrorKind::InvalidField`], or [`crate::ViewErrorKind::AllocationRefused`]
    /// before collecting excess payload data.
    pub fn push_event<K>(
        mut self,
        name: impl AsRef<str>,
        payload: impl IntoEventPayload<K>,
    ) -> Result<Self, ViewError> {
        self.effects.push_event(name, payload)?;
        Ok(self)
    }

    /// Set the event acknowledgement from a named `Field` record.
    ///
    /// # Errors
    /// Returns an admission error or a field error when the payload is not a record.
    pub fn reply_record(mut self, record: &impl Field) -> Result<Self, ViewError> {
        self.event_reply = EventOutcome::Reply(collect_record(record, &self.effects.budget)?);
        Ok(self)
    }

    /// Queue a client event from a named `Field` record.
    ///
    /// # Errors
    /// Returns an admission error or a field error when the payload is not a record.
    pub fn push_event_record(
        mut self,
        name: impl AsRef<str>,
        record: &impl Field,
    ) -> Result<Self, ViewError> {
        self.effects.push_event_record(name, record)?;
        Ok(self)
    }

    /// Queue a Phoenix flash message; see [`ViewEffects::put_flash`].
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn put_flash(
        mut self,
        kind: impl AsRef<str>,
        message: impl AsRef<str>,
    ) -> Result<Self, ViewError> {
        self.effects.put_flash(kind, message)?;
        Ok(self)
    }

    /// Clear all flash entries; see [`ViewEffects::clear_flash`].
    ///
    /// # Errors
    /// Returns a typed size/work limit if the budget is exhausted.
    pub fn clear_flash(mut self) -> Result<Self, ViewError> {
        self.effects.clear_flash()?;
        Ok(self)
    }

    /// Clear a single flash key; see [`ViewEffects::clear_flash_key`].
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn clear_flash_key(mut self, kind: impl AsRef<str>) -> Result<Self, ViewError> {
        self.effects.clear_flash_key(kind)?;
        Ok(self)
    }

    /// Queue rows for a stream; see [`ViewEffects::stream`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream`].
    pub fn stream<R: StreamRow>(
        mut self,
        key: StreamKey<R>,
        rows: impl IntoIterator<Item = (impl AsRef<str>, R)>,
        insert: StreamInsert,
    ) -> Result<Self, ViewError> {
        self.effects.stream(key, rows, insert)?;
        Ok(self)
    }

    /// Replace a stream's rows on the client; see [`ViewEffects::stream_reset`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream`].
    pub fn stream_reset<R: StreamRow>(
        mut self,
        key: StreamKey<R>,
        rows: impl IntoIterator<Item = (impl AsRef<str>, R)>,
        insert: StreamInsert,
    ) -> Result<Self, ViewError> {
        self.effects.stream_reset(key, rows, insert)?;
        Ok(self)
    }

    /// Insert or update one stream row; see [`ViewEffects::stream_insert`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream`].
    pub fn stream_insert<R: StreamRow>(
        mut self,
        key: StreamKey<R>,
        dom_id: impl AsRef<str>,
        row: R,
        insert: StreamInsert,
    ) -> Result<Self, ViewError> {
        self.effects.stream_insert(key, dom_id, row, insert)?;
        Ok(self)
    }

    /// Clear all rows from a stream; see [`ViewEffects::stream_clear`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream_clear`].
    pub fn stream_clear<R: StreamRow>(mut self, key: StreamKey<R>) -> Result<Self, ViewError> {
        self.effects.stream_clear(key)?;
        Ok(self)
    }

    /// Remove one stream row; see [`ViewEffects::stream_delete_by_dom_id`].
    ///
    /// # Errors
    /// The same as [`ViewEffects::stream_delete_by_dom_id`].
    pub fn stream_delete_by_dom_id<R: StreamRow>(
        mut self,
        key: StreamKey<R>,
        dom_id: impl AsRef<str>,
    ) -> Result<Self, ViewError> {
        self.effects.stream_delete_by_dom_id(key, dom_id)?;
        Ok(self)
    }

    /// Select a live patch.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::MultipleNavigation`] if this result already selected navigation.
    pub fn push_patch(mut self, to: InternalRoute, replace: bool) -> Result<Self, ViewError> {
        self.effects.push_patch(to, replace)?;
        Ok(self)
    }

    /// Select a live navigation.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::MultipleNavigation`] if this result already selected navigation.
    pub fn push_navigate(mut self, to: InternalRoute, replace: bool) -> Result<Self, ViewError> {
        self.effects.push_navigate(to, replace)?;
        Ok(self)
    }
}

/// Failure of a callback that can call BEAM code.
///
/// Returning either variant raises in the Phoenix process before any assign or
/// effect is published.
#[derive(Debug)]
pub enum LiveViewError {
    /// Field, limit, or application failure, raised as `badarg` or `system_limit`.
    View(ViewError),
    /// BEAM exceptions keep their class, reason, and stacktrace. A
    /// [`ViewCtx::call`] timeout raises `exit(timeout)`.
    Beam(BifCallError),
}

impl fmt::Display for LiveViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::View(err) => err.fmt(f),
            Self::Beam(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for LiveViewError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::View(err) => Some(err),
            Self::Beam(err) => Some(err),
        }
    }
}

impl From<ViewError> for LiveViewError {
    fn from(err: ViewError) -> Self {
        Self::View(err)
    }
}

impl From<BifCallError> for LiveViewError {
    fn from(err: BifCallError) -> Self {
        Self::Beam(err)
    }
}

impl From<ImportError> for LiveViewError {
    fn from(err: ImportError) -> Self {
        Self::Beam(err.into())
    }
}

pub(crate) type StepFuture<'ctx, T> =
    Pin<Box<dyn Future<Output = Result<T, LiveViewError>> + Send + 'ctx>>;
pub(crate) type StepFn<T> =
    Box<dyn for<'ctx, 'inv> FnOnce(&'ctx mut ViewCtx<'inv>) -> StepFuture<'ctx, T> + Send>;

/// Result of [`LiveView::prepare_mount`].
#[expect(
    clippy::large_enum_variant,
    reason = "Keep the synchronous reply inline"
)]
pub enum MountDecision<I, A> {
    /// Complete mount on the calling process's current turn.
    Ready(ViewReady<A>),
    /// Pass owned input to the async mount callback.
    Continue(I),
}

impl<I, A> From<ViewReady<A>> for MountDecision<I, A> {
    fn from(ready: ViewReady<A>) -> Self {
        Self::Ready(ready)
    }
}

/// Result of [`LiveView::prepare_params`].
#[expect(
    clippy::large_enum_variant,
    reason = "Keep the synchronous reply inline"
)]
pub enum ParamsDecision<I, A> {
    /// Preserve socket assigns. Any flash queued during preparation still applies.
    Unchanged,
    /// Complete the route change on the calling process's current turn.
    Ready(ViewReady<A>),
    /// Pass the owned route and assigns to the async params callback.
    Continue {
        /// Application input projected during preparation.
        input: I,
        /// Validated internal route.
        route: InternalRoute,
        /// Current socket-owned assigns.
        assigns: A,
    },
}

impl<I, A> From<ViewReady<A>> for ParamsDecision<I, A> {
    fn from(ready: ViewReady<A>) -> Self {
        Self::Ready(ready)
    }
}

/// Uninhabited message type for unused LiveView channels.
pub use dreamvm::process::NoMessage as Never;

/// Use [`NoMessage`] when a view receives no server `handle_info` messages.
pub type NoInfo = NoMessage;

/// Use [`NoMessage`] when a view handles no client `handle_event` events.
pub type NoEvent = NoMessage;

impl Field for NoMessage {
    fn read(value: MapValueRef<'_>, budget: &ProjectionBudget) -> Result<Self, ViewError> {
        crate::__private::enum_tag(&value, budget)?;
        Err(ViewError::unknown_event())
    }

    fn write(&self, _: &ProjectionBudget) -> Result<Value, ViewError> {
        match *self {}
    }
}

impl LiveEvent for NoMessage {
    fn decode(_: &str, _: Payload<'_>, _: &ProjectionBudget) -> Result<Self, ViewError> {
        Err(ViewError::unknown_event())
    }
}

/// Three-state host assign representation distinguishing absence from an
/// explicit `:nil` value.
///
/// `MountCtx::try_host_assign<T>` classifies the incoming map entry FIRST at
/// the map-lookup layer BEFORE calling `T::read`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostAssign<T> {
    /// The key was absent from the incoming map.
    Absent,
    /// The key was present but mapped to `:nil`.
    Nil,
    /// The key was present and decoded as `T`.
    Present(T),
}

impl<T> HostAssign<T> {
    /// Collapse `Absent` and `Nil` to `None`.
    pub fn into_option(self) -> Option<T> {
        match self {
            Self::Absent | Self::Nil => None,
            Self::Present(v) => Some(v),
        }
    }
}

/// Scoped context for [`LiveView::prepare_mount`] and [`LiveView::prepare_params`].
///
/// These callbacks borrow the Phoenix process's heap. Pass owned input in a
/// continuation decision to call BEAM code from the async callback.
pub struct MountCtx<'a> {
    pub(crate) pid: &'a Pid,
    pub(crate) connected: bool,
    pub(crate) live_action: Option<String>,
    pub(crate) budget: &'a ProjectionBudget,
    pub(crate) flash_ops: Vec<FlashOp>,
    pub(crate) discarded_flash_cost: (usize, usize),
    pub(crate) host_assigns: Option<crate::MapValueRef<'a>>,
}

impl MountCtx<'_> {
    /// The Phoenix process running this callback. Once connected, this is the
    /// LiveView channel process that receives `handle_info` messages.
    #[must_use]
    pub fn pid(&self) -> Pid {
        self.pid.clone()
    }

    /// `false` during the initial HTTP render, `true` once the socket connects.
    #[must_use]
    pub const fn connected(&self) -> bool {
        self.connected
    }

    /// Phoenix router action (`live "/items/new", ItemsLive, :new`) from
    /// `socket.assigns.live_action`, as its atom name. `None` when the route
    /// declares no action. Rust assigns never overwrite it.
    #[must_use]
    pub fn live_action(&self) -> Option<&str> {
        self.live_action.as_deref()
    }

    /// Shared ledger for every field this callback decodes.
    #[must_use]
    pub const fn budget(&self) -> &ProjectionBudget {
        self.budget
    }

    /// Read a host-side assign from the socket assigns map.
    ///
    /// Uses [`Field::missing`] for an absent key and [`Field::read`] for a
    /// present term. `host_assign::<Option<T>>("k")` yields `Ok(None)` for
    /// BOTH an absent key and a present `:nil` value.
    ///
    /// Available in `mount` and `handle_params`. Values needed in
    /// `handle_event`, `handle_info`, or `render` belong in the declared
    /// [`Assigns`] struct.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::InvalidField`] if the key exceeds 255 characters,
    /// the assigns map is unavailable, or the field cannot be decoded.
    pub fn host_assign<T: Field>(&self, key: &str) -> Result<T, ViewError> {
        if key.chars().count() > 255 {
            return Err(ViewError::invalid_field());
        }
        let assigns = self.host_assigns.ok_or_else(ViewError::invalid_field)?;
        self.budget.nodes(1)?;
        let key_atom = Atom::try_from(key).map_err(|_| ViewError::invalid_field())?;
        assigns
            .with_atom_map_value_budgeted(&key_atom, &self.budget.lookups, |v| {
                T::read(v, self.budget)
            })?
            .unwrap_or_else(T::missing)
    }

    /// Read a host-side assign with three-state classification.
    ///
    /// Classifies the map entry BEFORE calling `T::read`:
    /// - Absent key -> `Ok(HostAssign::Absent)`
    /// - Present `:nil` -> `Ok(HostAssign::Nil)`
    /// - Present non-`:nil` -> decodes via `T::read` -> `Ok(HostAssign::Present(val))`
    ///
    /// `try_host_assign::<Option<T>>("k")` returns `Absent`, `Nil`, or
    /// `Present(Some(val))`.
    ///
    /// # Errors
    /// Returns [`crate::ViewErrorKind::InvalidField`] if the key exceeds 255 characters,
    /// the assigns map is unavailable, or the field cannot be decoded.
    pub fn try_host_assign<T: Field>(&self, key: &str) -> Result<HostAssign<T>, ViewError> {
        if key.chars().count() > 255 {
            return Err(ViewError::invalid_field());
        }
        let assigns = self.host_assigns.ok_or_else(ViewError::invalid_field)?;
        self.budget.nodes(1)?;
        let key_atom = Atom::try_from(key).map_err(|_| ViewError::invalid_field())?;
        assigns
            .with_atom_map_value_budgeted(&key_atom, &self.budget.lookups, |v| {
                if v.as_atom()?.is_some_and(|a| a.as_str() == "nil") {
                    Ok(HostAssign::<T>::Nil)
                } else {
                    T::read(v, self.budget).map(HostAssign::Present)
                }
            })?
            .unwrap_or(Ok(HostAssign::Absent))
    }

    /// Queue a Phoenix flash message, applied before navigation.
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn put_flash(
        &mut self,
        kind: impl AsRef<str>,
        message: impl AsRef<str>,
    ) -> Result<(), ViewError> {
        let (kind, message) = (kind.as_ref(), message.as_ref());
        self.budget.nodes(crate::dispatch::FLASH_PUT_NODES)?;
        crate::dispatch::admit_text(kind, self.budget)?;
        crate::dispatch::admit_text(message, self.budget)?;
        let ops = &mut self.flash_ops;
        ops.try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        ops.push(FlashOp::Put(kind.to_owned(), message.to_owned()));
        Ok(())
    }

    /// Clear all flash entries, replacing prior queued ops in this turn.
    ///
    /// # Errors
    /// Returns a typed size/work limit if the budget is exhausted.
    pub fn clear_flash(&mut self) -> Result<(), ViewError> {
        self.budget.nodes(crate::dispatch::FLASH_CLEAR_NODES)?;
        let ops = &mut self.flash_ops;
        for op in ops.iter() {
            let (n, b) = crate::dispatch::flash_op_cost(op);
            self.discarded_flash_cost.0 += n;
            self.discarded_flash_cost.1 += b;
        }
        ops.clear();
        ops.try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        ops.push(FlashOp::ClearAll);
        Ok(())
    }

    /// Clear a single flash key.
    ///
    /// # Errors
    /// Returns a typed size/work limit or [`crate::ViewErrorKind::AllocationRefused`] before queueing.
    pub fn clear_flash_key(&mut self, kind: impl AsRef<str>) -> Result<(), ViewError> {
        let kind = kind.as_ref();
        self.budget.nodes(crate::dispatch::FLASH_CLEAR_KEY_NODES)?;
        crate::dispatch::admit_text(kind, self.budget)?;
        let ops = &mut self.flash_ops;
        ops.try_reserve(1)
            .map_err(|_| ViewError::allocation_refused())?;
        ops.push(FlashOp::ClearKey(kind.to_owned()));
        Ok(())
    }

    /// Start a result using this view's effect staging limits.
    pub fn view_ready<A>(&self, assigns: A) -> ViewReady<A> {
        ViewReady::with_limits(assigns, self.budget.limits)
    }
}

/// Async callback context running on the original Phoenix process.
///
/// Every call made here has the LiveView's own pid as its caller, so
/// `Phoenix.PubSub.subscribe` subscribes the LiveView itself. While a call is
/// pending the process handles no other event or message. If the process exits,
/// the callback future is dropped and publishes nothing.
///
/// The context cannot outlive its callback or be shared between threads.
pub struct ViewCtx<'inv> {
    bif: BifAsyncCtx<'inv>,
    connected: bool,
    live_action: Option<String>,
    pub(crate) effects: ViewEffects,
    pub(crate) event_reply: EventOutcome,
}

impl<'inv> ViewCtx<'inv> {
    pub(crate) fn new(
        bif: BifAsyncCtx<'inv>,
        connected: bool,
        live_action: Option<String>,
        limits: Limits,
    ) -> Self {
        Self {
            bif,
            connected,
            live_action,
            effects: ViewEffects::with_limits(limits),
            event_reply: EventOutcome::NoReply,
        }
    }

    /// The Phoenix process running this callback.
    #[must_use]
    pub fn pid(&self) -> Pid {
        self.bif.pid()
    }

    /// `false` during the initial HTTP render, `true` once the socket connects.
    #[must_use]
    pub const fn connected(&self) -> bool {
        self.connected
    }

    /// Phoenix router action (`live "/items/new", ItemsLive, :new`) from
    /// `socket.assigns.live_action`, as its atom name. `None` when the route
    /// declares no action. Rust assigns never overwrite it.
    #[must_use]
    pub fn live_action(&self) -> Option<&str> {
        self.live_action.as_deref()
    }

    /// Fresh ledger for values this callback builds.
    #[must_use]
    pub const fn budget(&self) -> &ProjectionBudget {
        &self.effects.budget
    }

    /// Queue a Phoenix flash message. See [`ViewEffects::put_flash`].
    ///
    /// # Errors
    /// Returns an admission or allocation error.
    pub fn put_flash(
        &mut self,
        kind: impl AsRef<str>,
        message: impl AsRef<str>,
    ) -> Result<(), ViewError> {
        self.effects.put_flash(kind, message)
    }

    /// Clear all flash entries. See [`ViewEffects::clear_flash`].
    ///
    /// # Errors
    /// Returns an admission or allocation error.
    pub fn clear_flash(&mut self) -> Result<(), ViewError> {
        self.effects.clear_flash()
    }

    /// Clear a single flash key. See [`ViewEffects::clear_flash_key`].
    ///
    /// # Errors
    /// Returns an admission or allocation error.
    pub fn clear_flash_key(&mut self, kind: impl AsRef<str>) -> Result<(), ViewError> {
        self.effects.clear_flash_key(kind)
    }

    /// Stage an event acknowledgement. A reply on the returned `ViewReady` takes precedence.
    ///
    /// # Errors
    /// Returns an admission error or a field error when the payload is not a record.
    pub fn reply_record(&mut self, record: &impl Field) -> Result<(), ViewError> {
        self.event_reply = EventOutcome::Reply(collect_record(record, &self.effects.budget)?);
        Ok(())
    }

    /// Stage a client event before those on the returned `ViewReady`.
    ///
    /// # Errors
    /// Returns an admission error or a field error when the payload is not a record.
    pub fn push_event_record(
        &mut self,
        name: impl AsRef<str>,
        record: &impl Field,
    ) -> Result<(), ViewError> {
        self.effects.push_event_record(name, record)
    }

    /// Look up an extension registered on this VM.
    pub fn extension<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.bif.extension()
    }

    /// Look up a VM extension with a diagnostic for dev-reload restrictions.
    ///
    /// # Errors
    /// Returns an extension error when extensions are unavailable in this callback.
    pub fn try_extension<T: Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, dreamvm::embed::ExtensionError> {
        self.bif.try_extension()
    }

    /// Start a result using this view's effect staging limits.
    pub fn ready<A>(&self, assigns: A) -> ViewReady<A> {
        ViewReady::with_limits(assigns, self.effects.budget.limits)
    }

    /// Resource owner tied to the Phoenix process's lifetime.
    #[must_use]
    pub const fn resource_owner(&self) -> &ResourceOwner {
        self.bif.resource_owner()
    }

    /// Whether the Phoenix process has exited or the VM is stopping.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.bif.is_cancelled()
    }

    /// The underlying BIF context, for helpers shared with `#[bif]` functions.
    pub const fn bif(&mut self) -> &mut BifAsyncCtx<'inv> {
        &mut self.bif
    }

    /// Call a service and wait for its reply, as `GenServer.call/3` does. The
    /// service sees this process as its caller. A timeout does not cancel work
    /// the service accepted, and a late reply is discarded.
    ///
    /// # Errors
    /// Returns [`BifCallError`] on timeout, service exit, or codec failure.
    pub fn call<Req: Request>(
        &mut self,
        dest: impl Into<ProcessDest>,
        req: Req,
        timeout: Duration,
    ) -> impl Future<Output = Result<Req::Reply, BifCallError>> + Send + '_ {
        self.bif.call(dest, req, timeout)
    }

    /// Send a message without waiting.
    ///
    /// # Errors
    /// Returns [`BifCallError`] for an unregistered name or codec failure.
    pub fn send<M: Encode>(
        &mut self,
        dest: impl Into<ProcessDest>,
        msg: M,
    ) -> Result<(), BifCallError> {
        self.bif.send(dest, msg)
    }

    /// Call `module:function(args)` on this process.
    ///
    /// # Errors
    /// Returns [`BifCallError::Raised`] if the function raises. Propagating it
    /// with `?` raises the same exception in Phoenix.
    pub fn apply<Resp>(
        &mut self,
        module: &str,
        function: &str,
        args: impl EvalArgs,
    ) -> impl Future<Output = Result<Resp, BifCallError>> + Send + '_
    where
        Resp: for<'de> Decode<'de>,
    {
        self.bif.apply(module, function, args)
    }

    /// Like [`apply`](Self::apply), returning a BEAM exception as `Ok(Err(_))`.
    ///
    /// # Errors
    /// Returns [`BifCallError`] for failures other than a raised exception.
    pub fn apply_caught<Resp>(
        &mut self,
        module: &str,
        function: &str,
        args: impl EvalArgs,
    ) -> impl Future<Output = Result<Result<Resp, BeamRaised>, BifCallError>> + Send + '_
    where
        Resp: for<'de> Decode<'de>,
    {
        self.bif.apply_caught(module, function, args)
    }

    /// Call `target` with a tuple of differently typed arguments, returning a
    /// BEAM exception as `Ok(Err(_))`.
    ///
    /// # Errors
    /// Returns [`BifCallError`] for failures other than a raised exception.
    pub fn apply_mfa_caught<Resp>(
        &mut self,
        target: impl Borrow<Mfa>,
        args: impl EvalArgs,
    ) -> impl Future<Output = Result<Result<Resp, BeamRaised>, BifCallError>> + Send + '_
    where
        Resp: for<'de> Decode<'de>,
    {
        self.bif.apply_mfa_caught(target, args)
    }

    /// Call a BEAM fun on this process.
    ///
    /// # Errors
    /// Returns [`BifCallError::Raised`] if the fun raises.
    pub fn call_fun<Resp>(
        &mut self,
        fun: &impl Encode,
        args: impl EvalArgs,
    ) -> impl Future<Output = Result<Resp, BifCallError>> + Send + '_
    where
        Resp: for<'de> Decode<'de>,
    {
        self.bif.call_fun(fun, args)
    }

    /// Like [`call_fun`](Self::call_fun), returning a BEAM exception as `Ok(Err(_))`.
    ///
    /// # Errors
    /// Returns [`BifCallError`] for failures other than a raised exception.
    pub fn call_fun_caught<Resp>(
        &mut self,
        fun: &impl Encode,
        args: impl EvalArgs,
    ) -> impl Future<Output = Result<Result<Resp, BeamRaised>, BifCallError>> + Send + '_
    where
        Resp: for<'de> Decode<'de>,
    {
        self.bif.call_fun_caught(fun, args)
    }

    /// Wait without blocking a scheduler thread.
    ///
    /// # Errors
    /// Returns [`BifCallError::Cancelled`] if the process exited or the VM stopped.
    pub fn sleep(
        &mut self,
        duration: Duration,
    ) -> impl Future<Output = Result<(), BifCallError>> + Send + '_ {
        self.bif.sleep(duration)
    }

    /// Read this process's dictionary. `Ok(None)` means the key is absent.
    ///
    /// # Errors
    /// Returns [`BifCallError`] on codec failure or cancellation.
    pub fn pdict_get<K, V>(
        &mut self,
        key: K,
    ) -> impl Future<Output = Result<Option<V>, BifCallError>> + Send + '_
    where
        K: Encode,
        V: for<'de> Decode<'de>,
    {
        self.bif.pdict_get(key)
    }

    /// Write this process's dictionary, returning the previous value.
    ///
    /// # Errors
    /// Returns [`BifCallError`] on codec failure or cancellation.
    pub fn pdict_put<K, V, Prev>(
        &mut self,
        key: K,
        val: V,
    ) -> impl Future<Output = Result<Option<Prev>, BifCallError>> + Send + '_
    where
        K: Encode,
        V: Encode,
        Prev: for<'de> Decode<'de>,
    {
        self.bif.pdict_put(key, val)
    }
}

impl ImportArgumentEncoder for ViewCtx<'_> {
    fn begin_import_args(&self, arity: usize) -> Result<ImportArgBuilder<'_>, ImportError> {
        self.bif.begin_import_args(arity)
    }

    fn encode_import_arg<T: Encode>(&self, value: &T) -> Result<DetachedTermSlab, ImportError> {
        self.bif.encode_import_arg(value)
    }
}

impl PrepareProcessImportHost for ViewCtx<'_> {}

impl AsyncProcessImportHost for ViewCtx<'_> {
    fn invoke_process_import(
        &mut self,
        registration: &'static BeamModuleImportDeclaration,
        args: ImportArgPack,
    ) -> impl Future<Output = Result<ImportReply, ImportError>> + Send + '_ {
        self.bif.invoke_process_import(registration, args)
    }
}

/// Typed callbacks on Phoenix's original process.
///
/// Return a ready decision during preparation to finish in the current turn.
/// A continuation moves owned input into an ordinary `async fn` on the same
/// Phoenix process.
pub trait LiveView: Send + Sync + Sized + 'static {
    /// Name that `use DreamVM.LiveView, view: "..."` selects.
    const NAME: &'static str;
    /// Socket-owned application assigns.
    type Assigns: Assigns + Send + 'static;
    /// Client event protocol (browser numbers remain string fields).
    type Event: LiveEvent + Send + 'static;
    /// Ordinary atom or `{tag, record}` server messages.
    type Info: Field + Send + 'static;
    /// Owned data passed to async mount.
    type MountInput: Send + 'static;
    /// Owned data passed to async route handling.
    type ParamsInput: Send + 'static;

    /// Compiled checked template.
    fn template() -> &'static Template<Self::Assigns>;

    /// Check this view's template against its client event type.
    ///
    /// # Panics
    /// Panics if a static event binding has no corresponding event variant.
    fn assert_events_valid() {
        Self::template().assert_events_valid::<Self::Event>();
    }

    /// Set per-phase input, output, render, and effect limits for this view.
    /// Each limit is capped at the corresponding host default.
    fn limits() -> Limits {
        Limits::default()
    }

    /// Build initial socket assigns. Phoenix runs this twice: for the HTTP
    /// render and again when the socket connects. Subscribe only when
    /// [`MountCtx::connected`] is true.
    ///
    /// # Errors
    /// Returns the application callback or bounded field error; Phoenix handles it through its ordinary callback failure lifecycle.
    fn prepare_mount(
        params: Payload<'_>,
        session: Payload<'_>,
        connect_params: Payload<'_>,
        ctx: &mut MountCtx<'_>,
    ) -> Result<MountDecision<Self::MountInput, Self::Assigns>, ViewError>;

    /// Run mount when preparation returns [`MountDecision::Continue`].
    ///
    /// # Errors
    /// Returns a callback error. The default rejects a continuation.
    fn mount<'ctx, 'inv>(
        input: Self::MountInput,
        ctx: &'ctx mut ViewCtx<'inv>,
    ) -> impl Future<Output = Result<ViewReady<Self::Assigns>, LiveViewError>> + Send + 'ctx {
        let _ = (input, ctx);
        std::future::ready(Err(ViewError::invalid_field().into()))
    }

    /// Handle one declared browser event with owned temporary assigns.
    ///
    /// # Errors
    /// Returns the callback's error before any assign or effect is published.
    fn handle_event<'ctx, 'inv>(
        event: Self::Event,
        assigns: Self::Assigns,
        ctx: &'ctx mut ViewCtx<'inv>,
    ) -> impl Future<Output = Result<ViewReady<Self::Assigns>, LiveViewError>> + Send + 'ctx {
        let _ = (event, assigns, ctx);
        std::future::ready(Err(ViewError::invalid_field().into()))
    }

    /// Handle a declared server notification. Unknown tags are ignored by dispatch.
    ///
    /// # Errors
    /// Returns the callback's error before any assign or effect is published.
    fn handle_info<'ctx, 'inv>(
        info: Self::Info,
        assigns: Self::Assigns,
        ctx: &'ctx mut ViewCtx<'inv>,
    ) -> impl Future<Output = Result<ViewReady<Self::Assigns>, LiveViewError>> + Send + 'ctx {
        let _ = info;
        std::future::ready(Ok(ctx.ready(assigns)))
    }

    /// Handle Phoenix's initial route and live patches without rerunning mount.
    ///
    /// # Errors
    /// Returns a route, projection or application callback error before publication.
    fn prepare_params(
        params: Payload<'_>,
        route: InternalRoute,
        assigns: Self::Assigns,
        ctx: &mut MountCtx<'_>,
    ) -> Result<ParamsDecision<Self::ParamsInput, Self::Assigns>, ViewError> {
        let _ = (params, route, assigns, ctx);
        Ok(ParamsDecision::Unchanged)
    }

    /// Handle the route when preparation returns [`ParamsDecision::Continue`].
    ///
    /// # Errors
    /// Returns a callback error before any assigns or effects are published.
    fn handle_params<'ctx, 'inv>(
        input: Self::ParamsInput,
        route: InternalRoute,
        assigns: Self::Assigns,
        ctx: &'ctx mut ViewCtx<'inv>,
    ) -> impl Future<Output = Result<ViewReady<Self::Assigns>, LiveViewError>> + Send + 'ctx {
        let _ = (input, route);
        std::future::ready(Ok(ctx.ready(assigns)))
    }
}
