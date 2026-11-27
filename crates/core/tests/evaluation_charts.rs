use research_core::Workspace;
use serde_json::{Value, json};
use uuid::Uuid;

fn add_evaluation(
    workspace: &Workspace,
    owner: Uuid,
    template: Uuid,
    version: u32,
    values: [Option<f64>; 3],
) -> Uuid {
    let id = Uuid::new_v4();
    let scores: Vec<_> = ["value", "barrier", "interest"]
        .into_iter()
        .zip(values)
        .map(|(key, value)| json!({"dimension_key":key,"value":value}))
        .collect();
    workspace.apply_batch(Uuid::new_v4(), json!({"operations":[{
        "action":"create","kind":"evaluation","id":id,"fields":{"owner_id":owner,"owner_type":"category",
        "owner_role_at_evaluation":"direction","template_snapshot":{"title":"图表模板","template_id":template,
        "version":version,"dimensions":[
            {"key":"value","title":"价值","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}},
            {"key":"barrier","title":"门槛","min":2,"max":12,"weight":1,"direction":"lower_better","anchors":{}},
            {"key":"interest","title":"兴趣","min":0,"max":10,"weight":1,"direction":"higher_better","anchors":{}}
        ]},"scores":scores}
    }]})).unwrap();
    id
}

fn select(workspace: &Workspace, owner: Uuid, evaluation: Uuid) -> i64 {
    workspace
        .select_evaluation(
            Uuid::new_v4(),
            owner,
            workspace.record(owner).unwrap().revision,
            Some(evaluation),
        )
        .unwrap()["workspace_revision"]
        .as_i64()
        .unwrap()
}

#[test]
fn charts_use_normalized_axes_and_historical_ranks_on_the_same_scored_cohort() {
    let temporary = tempfile::tempdir().unwrap();
    let workspace = Workspace::create(temporary.path().join("比较"), "历史比较").unwrap();
    let template = Uuid::new_v4();
    let ids: [Uuid; 4] = std::array::from_fn(|_| Uuid::new_v4());
    let rows: Vec<_> = ids.iter().zip(["甲方案", "乙方案", "丙方案", "部分评分"]).map(|(id,title)|
        json!({"action":"create","kind":"category","id":id,"fields":{"title":title,"role":"direction"}})).collect();
    workspace
        .apply_batch(Uuid::new_v4(), json!({"operations":rows}))
        .unwrap();
    for (owner, values) in ids.into_iter().zip([
        [Some(2.0), Some(10.0), Some(2.0)],
        [Some(8.0), Some(4.0), Some(8.0)],
        [Some(5.0), Some(7.0), Some(5.0)],
        [Some(5.0), None, Some(5.0)],
    ]) {
        select(
            &workspace,
            owner,
            add_evaluation(&workspace, owner, template, 1, values),
        );
    }
    let candidate = add_evaluation(
        &workspace,
        ids[0],
        template,
        1,
        [Some(8.0), Some(4.0), Some(8.0)],
    );
    let baseline = select(&workspace, ids[0], candidate);
    add_evaluation(
        &workspace,
        ids[0],
        template,
        1,
        [Some(10.0), Some(2.0), Some(10.0)],
    );

    let comparison = workspace.compare_evaluations(&ids).unwrap();
    assert_eq!(comparison["comparable"], true);
    let axes = &comparison["items"][0]["chart_dimensions"];
    assert_eq!(axes["barrier"]["raw"], 4.0);
    assert_eq!(axes["barrier"]["normalized"], 8.0);
    assert!(
        comparison["items"][3]["chart_dimensions"]
            .get("barrier")
            .is_none()
    );
    assert_eq!(comparison["items"][3]["summary"]["score"], Value::Null);
    let revision = comparison["workspace_revision"].as_i64().unwrap();
    let report = workspace
        .evaluation_rank_changes(&ids, None, Some(revision))
        .unwrap();
    assert_eq!(report["baseline"], baseline);
    assert_eq!(report["events"][0]["revision"], baseline);
    assert_eq!(report["cohort_size"], 3);
    let ranks: Vec<_> = report["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["before_rank"].as_u64(), row["current_rank"].as_u64()))
        .collect();
    assert_eq!(
        ranks,
        [
            (Some(3), Some(1)),
            (Some(1), Some(1)),
            (Some(2), Some(3)),
            (None, None)
        ]
    );
    assert!((report["rows"][0]["before_score"].as_f64().unwrap() - 2.0).abs() < 1e-10);
    assert!((report["rows"][0]["current_score"].as_f64().unwrap() - 8.0).abs() < 1e-10);
    assert_eq!(report["rows"][3]["current_score"], Value::Null);

    let earlier = report["events"][3]["revision"].as_i64().unwrap();
    let earlier_report = workspace
        .evaluation_rank_changes(&ids, Some(earlier), Some(revision))
        .unwrap();
    assert_eq!(earlier_report["baseline"], earlier);
    assert_eq!(earlier_report["cohort_size"], 1);
    assert_eq!(earlier_report["rows"][0]["before_rank"], Value::Null);
    assert_eq!(
        workspace
            .evaluation_rank_changes(&ids, Some(revision), Some(revision))
            .unwrap_err()
            .code,
        "INVALID_INPUT"
    );
    let another_version = add_evaluation(
        &workspace,
        ids[1],
        template,
        2,
        [Some(8.0), Some(4.0), Some(8.0)],
    );
    select(&workspace, ids[1], another_version);
    assert_eq!(
        workspace
            .evaluation_rank_changes(&ids, None, Some(revision))
            .unwrap_err()
            .code,
        "PLAN_STALE"
    );
    assert_eq!(
        workspace.compare_evaluations(&ids).unwrap()["comparable"],
        false
    );
    assert_eq!(
        workspace.evaluation_rank_changes(&ids, None, None).unwrap()["comparable"],
        false
    );
}
