use std::path::Path;
use tl_app::{
    harbor_task::HarborBuild,
    material_review::{apply_review, review_materials, ReviewAction},
    materials::import_material,
    tasks::create_task,
    MaterialRole, Task,
};

pub fn sales(home: &Path, input: &str) -> (Task, HarborBuild) {
    let initial = create_task(home).unwrap();
    let path = Path::new("../../fixtures/delivery/sales")
        .join(input)
        .canonicalize()
        .unwrap();
    let task = import_material(home, &initial.task_id, 1, &path, MaterialRole::Input).unwrap();
    let version_id = task.uses[0].version_id.clone();
    let report = review_materials(home, &task.task_id, task.revision).unwrap();
    let task = apply_review(
        home,
        &task.task_id,
        task.revision,
        &report.scope_id,
        ReviewAction::Confirm {
            version_ids: vec![version_id.clone()],
            business_checked: true,
        },
    )
    .unwrap();
    let request = HarborBuild {
        task_id: task.task_id.clone(),
        revision: task.revision,
        version_id,
        output_name: "汇总.xlsx".into(),
        weight: 100,
        requirement: "按客户核对订单。".into(),
        previous_digest: None,
    };
    (task, request)
}
