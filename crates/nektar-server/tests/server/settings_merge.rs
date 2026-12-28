//! The page's settings, changed a few at a time: what one page changes leaves alone what
//! another device has set since.

use super::*;

async fn stored(nektar: &Nektar) -> Value {
    call(nektar, "GET", "/store/settings", None, &PAGE)
        .await
        .json()
}

#[tokio::test]
async fn a_page_that_changes_one_setting_leaves_the_others_as_they_are_stored() {
    let nektar = nektar().await;
    let all = json!({"theme": "dark", "toolRounds": 8, "model": "gemma"});
    let saved = call(&nektar, "PUT", "/store/settings", Some(all), &PAGE).await;
    assert_eq!(saved.status, 204, "{}", saved.text());

    // a page that has the limit as it was before changes its theme, and drops its model
    let changed = json!({"theme": "light", "model": null});
    let merged = call(&nektar, "PATCH", "/store/settings", Some(changed), &PAGE).await;
    assert_eq!(merged.status, 204, "{}", merged.text());
    assert_eq!(
        stored(&nektar).await,
        json!({"theme": "light", "toolRounds": 8, "model": null}),
    );

    // sent whole, they are replaced
    let fewer = json!({"theme": "dark"});
    let saved = call(
        &nektar,
        "PUT",
        "/store/settings",
        Some(fewer.clone()),
        &PAGE,
    )
    .await;
    assert_eq!(saved.status, 204, "{}", saved.text());
    assert_eq!(stored(&nektar).await, fewer);
}

#[tokio::test]
async fn settings_are_changed_by_the_page_only_and_as_an_object() {
    let nektar = nektar().await;
    let changed = json!({"theme": "light"});
    let outside = call(&nektar, "PATCH", "/store/settings", Some(changed), &[]).await;
    assert_eq!(outside.status, 403);
    let list = call(
        &nektar,
        "PATCH",
        "/store/settings",
        Some(json!(["theme"])),
        &PAGE,
    )
    .await;
    assert_eq!(list.status, 400, "{}", list.text());
    assert_eq!(stored(&nektar).await, json!({}));
}
