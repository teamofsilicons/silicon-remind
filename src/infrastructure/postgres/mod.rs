//! PostgreSQL connection management and durable repositories.
//!
//! Queries in this module use `SQLx`'s runtime-checked API. Building the crate
//! never requires a live database or a compile-time `DATABASE_URL`.

mod connection;
mod error;
mod models;
mod repository;
#[cfg(test)]
mod tests;

pub use connection::{HealthCheckError, connect, connect_lazy, health_check, migrate};
pub use error::RepositoryError;
pub use models::{
    ActorType, BulkScheduleStatusReplacement, CreateSchedule, ExecutionCursor, ExecutionRow,
    HookDestinationRewrap, HookDestinationRow, IdempotencyContext, IdempotentMutation,
    InternalEventReceiptRow, ListSchedules, MutableScheduleStatus, NewHookDestination,
    NewInternalEvent, Page, RevokedResourceCleanup, ScheduleCursor, SchedulePurgeResult,
    ScheduleReplacement, ScheduleResponse, ScheduleRow, ScheduleStatusChange,
    StoredIdempotentResponse,
};
pub use repository::{
    Claim, NextDue, Outcome, PostgresRepository, RenewedLease, Room, Settled, WebhookAnswer,
};
pub(crate) use repository::{
    OwnerCleanup, cleanup_owner_data, insert_internal_event_receipt, mark_internal_event_processed,
    validate_internal_event,
};
