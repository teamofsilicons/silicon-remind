//! Per-account request admission after credential verification and before other database work.
use crate::{error::AppError, infrastructure::limits::SharedLimits};

/// Requests one account may make in a minute, over all copies of the API together.
const REQUESTS_PER_MINUTE: u32 = 300;

#[derive(Clone, Debug)]
pub(crate) struct RequestBudget(SharedLimits);

impl RequestBudget {
    pub(crate) const fn new(limits: SharedLimits) -> Self {
        Self(limits)
    }

    pub(crate) async fn admit(&self, uuid: &str) -> Result<(), AppError> {
        if self
            .0
            .admit(&format!("account:{uuid}"), REQUESTS_PER_MINUTE)
            .await?
        {
            Ok(())
        } else {
            Err(AppError::RateLimited {
                retry_after_seconds: 60,
            })
        }
    }
}
