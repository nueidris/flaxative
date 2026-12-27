//! Authenticated, read-only instance experiment assignments.

use fluxer_proto::models::ExperimentAssignmentsResponse;
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /experiments`: assignments resolved for this client's authenticated account.
    pub async fn experiment_assignments(&self) -> Result<ExperimentAssignmentsResponse> {
        let request = self.request(Method::GET, self.api_url("/experiments"));
        self.execute_json(request, Retry::Once).await
    }
}
