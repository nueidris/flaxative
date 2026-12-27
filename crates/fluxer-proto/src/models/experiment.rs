//! The read-only per-account experiment assignments returned by `GET /experiments`.

use serde::{Deserialize, Serialize};

/// Assignments relevant to native client feature gates. Other wire assignments are ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperimentAssignmentsResponse {
    pub poll_interval_seconds: u32,
    pub poll_jitter_percent: u8,
    #[serde(default)]
    pub assignments: ExperimentAssignments,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExperimentAssignments {
    #[serde(default)]
    pub self_assignable_roles: Option<SelfAssignableRolesAssignment>,
}

/// Server-resolved account assignment and instance rollout switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelfAssignableRolesAssignment {
    pub enabled: bool,
    #[serde(default)]
    pub experiment_enabled: bool,
}
