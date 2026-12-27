use fluxer_proto::models::ExperimentAssignmentsResponse;

const ASSIGNMENTS: &str = include_str!("../../../fixtures/rest/experiment_assignments.json");

#[test]
fn reads_self_assignable_assignment() {
    let response: ExperimentAssignmentsResponse = serde_json::from_str(ASSIGNMENTS).expect("fixture");
    let assignment = response.assignments.self_assignable_roles.expect("assignment");
    assert!(assignment.enabled);
    assert!(assignment.experiment_enabled);
}

#[test]
fn absent_assignment_is_missing_and_absent_instance_switch_defaults_off() {
    let missing: ExperimentAssignmentsResponse = serde_json::from_str(
        r#"{"poll_interval_seconds":300,"poll_jitter_percent":0,"assignments":{}}"#,
    ).expect("missing assignment parses");
    assert!(missing.assignments.self_assignable_roles.is_none());

    let disabled: ExperimentAssignmentsResponse = serde_json::from_str(
        r#"{"poll_interval_seconds":300,"poll_jitter_percent":0,"assignments":{"self_assignable_roles":{"enabled":true}}}"#,
    ).expect("legacy assignment parses");
    let assignment = disabled.assignments.self_assignable_roles.expect("assignment");
    assert!(assignment.enabled);
    assert!(!assignment.experiment_enabled);
}
