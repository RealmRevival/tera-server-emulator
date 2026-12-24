// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn connected_skills_follow_category_and_abnormality_rules() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // 11200 opens a category chain into 11230. 12100 shows its follow-up 12130 only while the
    // opener's on-shot abnormality 112 lasts, and 13100 is a change button that becomes 13110.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":11200,"IsNonDamaging":true,"StageDurationsMs":[1000],"Categories":[110],
             "ConnectionEffect":{"AbnormalityId":113,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":11100,"IsNonDamaging":true,"StageDurationsMs":[1000],"Categories":[999],
             "Connections":[{"SkillId":11230,"RequiredCategories":[110]}]},
            {"TemplateId":10101,"SkillId":11230,"IsNonDamaging":true,"StageDurationsMs":[150]},
            {"TemplateId":10101,"SkillId":12000,"IsNonDamaging":true,"StageDurationsMs":[150],
             "ConnectionEffect":{"AbnormalityId":112,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":12100,"IsNonDamaging":true,"StageDurationsMs":[150],
             "Connections":[{"SkillId":12130,"RequiredAbnormality":112}]},
            {"TemplateId":10101,"SkillId":12130,"IsNonDamaging":true,"StageDurationsMs":[150]},
            {"TemplateId":10101,"SkillId":13100,"RedirectSkillId":13110},
            {"TemplateId":10101,"SkillId":13110,"IsNonDamaging":true,"StageDurationsMs":[150]}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":112,"DurationMs":5000},{"Id":113,"DurationMs":5000}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    let stage = |id: u32| (1u64 << 28) | u64::from(id);

    // Without a previous category match the button plays itself.
    client.send(cast(11_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_100)
    );
    client.send(cast(11_200)).await;
    assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_200)
    );
    // During the category-110 opener the same button resolves to its connected skill.
    client.send(cast(11_100)).await;
    assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_230)
    );
    assert_eq!(
        client.receive_next::<S_ACTION_END>().await.SkillId,
        stage(11_230)
    );

    // A press within 250 ms of the opener's end still continues the chain. When the whole way
    // from the opener's request to the answer took longer, the press may have come too late.
    let asked = tokio::time::Instant::now();
    client.send(cast(11_200)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(11_100)).await;
    let next = client.receive_next::<S_ACTION_STAGE>().await.SkillId;
    if asked.elapsed() < Duration::from_millis(1000 + 250) {
        assert_eq!(next, stage(11_230));
    }
    client.receive_next::<S_ACTION_END>().await;

    // Later the chain starts over even though the opener's connection abnormality still
    // lasts.
    client.send(cast(11_200)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_200)
    );
    assert_eq!(
        client.receive_next::<S_ACTION_END>().await.SkillId,
        stage(11_200)
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    client.send(cast(11_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_100)
    );
    client.receive_next::<S_ACTION_END>().await;

    // The opener's on-shot abnormality enables the abnormality connection.
    client.send(cast(12_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 112);
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(12_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(12_130)
    );
    client.receive_next::<S_ACTION_END>().await;

    // A change button with no action of its own plays its redirect.
    client.send(cast(13_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(13_110)
    );
    client.receive_next::<S_ACTION_END>().await;

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn redirect_button_advances_abnormality_combo_chain_and_wraps() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // Models Valkyrie Slash: button 10199 redirects to 10100, which chains 10100 -> 10101 ->
    // 10102 -> 10103 via connection abnormalities 10155006..10155008, then restarts at 10100.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":10199,"RedirectSkillId":10100},
            {"TemplateId":10101,"SkillId":10100,"IsConnect":true,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10101,
             "Connections":[
                {"SkillId":10101,"RequiredAbnormality":10155006},
                {"SkillId":10102,"RequiredAbnormality":10155007},
                {"SkillId":10103,"RequiredAbnormality":10155008}
             ],
             "ConnectionEffect":{"AbnormalityId":10155006,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10101,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10102,
             "ConnectionEffect":{"AbnormalityId":10155007,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10102,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10103,
             "ConnectionEffect":{"AbnormalityId":10155008,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10103,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[
            {"Id":10155006,"DurationMs":4000},
            {"Id":10155007,"DurationMs":4000},
            {"Id":10155008,"DurationMs":4000}
        ]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = || C_START_SKILL {
        SkillId: (1u64 << 28) | 10_199,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    let stage = |id: u32| (1u64 << 28) | u64::from(id);

    for expected in [10_100, 10_101, 10_102, 10_103, 10_100] {
        client.send(cast()).await;
        assert_eq!(
            client.receive_next::<S_ACTION_STAGE>().await.SkillId,
            stage(expected),
            "expected combo step {expected}"
        );
    }

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_skill_without_a_cost_takes_that_of_the_button_that_turns_into_it() {
    // Rotation Combo: only the button names what the first strike costs. The second button turns
    // into a skill with a cost of its own.
    let skills = r#"[
        {"TemplateId":10106,"SkillId":300100,"RedirectSkillId":300110,"MpCost":15,
         "StageDurationsMs":[300]},
        {"TemplateId":10106,"SkillId":300110,"StageDurationsMs":[300],"SparesEnemies":true},
        {"TemplateId":10106,"SkillId":20100,"RedirectSkillId":20110,"MpCost":15,
         "StageDurationsMs":[300]},
        {"TemplateId":10106,"SkillId":20110,"MpCost":7,"StageDurationsMs":[300],
         "SparesEnemies":true}]"#;
    for (button, cost) in [(300_100, -15), (20_100, -7)] {
        super::placed::with_mob(5, 300.0, (skills, "[]"), |mut client, _| async move {
            client.send(super::placed::cast(button)).await;
            let paid = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
            assert_eq!(paid.Diff, cost);
        })
        .await;
    }
}
