use super::*;
use reqwest::Method;
use serde_json::json;

pub fn check(controller: &Controller, app: Retained<NSApplication>) {
    let (item, status) = menus(controller, &app);
    assert!(item.menu(app.mtm()).unwrap().itemWithTag(SHOW).is_some());
    NSStatusBar::systemStatusBar().removeStatusItem(&item);
    let mut ui = Ui::new(controller, app);
    ui.menu_status = Some(status);
    assert!(ui.defaults.is_none());
    assert!(std::env::var_os("AIT_HOME").is_some());
    ui.start_blocking();
    let host = ui.host.as_ref().expect("隔离服务启动失败");
    let client = host.client.clone();
    assert!(host.managed());
    let other = ui.rt.block_on(Host::start(Some(host.port))).unwrap();
    assert!(!other.managed());
    drop(other);
    let scratch = tempfile::tempdir_in(runtime::home()).unwrap();
    let cli = scratch.path().join("ait");
    host.install_cli(&cli).unwrap();
    host.install_cli(&cli).unwrap();
    let foreign = scratch.path().join("foreign-ait");
    std::fs::write(&foreign, "#!/bin/sh\necho custom\n").unwrap();
    assert!(host.install_cli(&foreign).is_err());
    let status = std::process::Command::new(cli)
        .arg("status")
        .env("AIT_URL", &client.address)
        .output()
        .unwrap();
    assert!(status.status.success());
    println!("service: started, reused, CLI OK");
    ui.main.input.set("Obsolete request");
    ui.main.schedule(Duration::ZERO);
    ui.tick();
    std::thread::sleep(Duration::from_millis(80));
    ui.main.input.set("A small step forward.\n\nNew paragraph.");
    ui.tick();
    let start = Instant::now();
    loop {
        ui.tick();
        if ui.main.output.get().contains("【译】New paragraph.") {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "translation timed out"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        ui.main.output.get(),
        "【译】A small step forward.\n\n【译】New paragraph."
    );
    println!("window: cancellation, ordered streaming OK");
    // Verify the card consumes a captured selection independently of system permissions.
    ui.card.input.set("A small step forward.");
    let start = Instant::now();
    while ui.card.output.get() != "【译】A small step forward." {
        ui.card.tick(&ui.rt, ui.host.as_ref());
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "card translation timed out"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    ui.card.clear();
    assert!(ui.card.output.get().is_empty());
    println!("card: selection translated and cleared");
    let parts = (0..60)
        .map(|i| format!("Paragraph {i} with a long test sentence. ").repeat(4))
        .collect::<Vec<_>>();
    let text = parts.join("\n\n");
    ui.main.preview(&text, false);
    ui.main.window.display();
    ui.main.input.scroll_to(600.);
    ui.main.tick(&ui.rt, ui.host.as_ref());
    assert!(ui.main.output.offset() > 0.);
    println!("window: scroll synchronization OK");
    ui.main.preview("🙂 First.\n\nSecond.", false);
    ui.main.input.text.setSelectedRange(NSRange::new(11, 3));
    ui.main.tick(&ui.rt, ui.host.as_ref());
    let layout = unsafe { ui.main.output.text.layoutManager() }.unwrap();
    let color = unsafe {
        layout.temporaryAttribute_atCharacterIndex_effectiveRange(
            NSBackgroundColorAttributeName,
            12,
            std::ptr::null_mut(),
        )
    };
    assert!(color.is_some());
    assert_eq!(
        ui.main.output.get(),
        "向前迈了一小步。\n\n清晨的第一缕阳光洒在河面上。"
    );
    let board = NSPasteboard::pasteboardWithUniqueName();
    let path = scratch.path().join("sample file.md");
    let url = NSURL::fileURLWithPath(&s(&path.to_string_lossy()));
    board.setString_forType(&url.absoluteString().unwrap(), unsafe {
        NSPasteboardTypeFileURL
    });
    assert_eq!(dropped_file(&board), Some(path));
    println!("selection highlighting and file drop URL OK");
    settings::check_shortcut();
    println!("shortcut capture and validation OK");
    ui.rt.block_on(async {
        let glossary = client.glossary().await.unwrap();
        assert!(client.save_glossary("invalid".into()).await.is_err());
        assert_eq!(client.glossary().await.unwrap(), glossary);
        println!("glossary: rejected invalid input, preserved original");
        for (name, text) in [
            ("draft.md", "# Hello world\n\nA new day.\n"),
            (
                "draft.srt",
                "1\n00:00:01,000 --> 00:00:02,000\nHello world.\n",
            ),
        ] {
            let path = scratch.path().join(name);
            data::save_text(&path, text, false).unwrap();
            let doc = data::Document::read(&path).unwrap();
            let target = doc.output("zh");
            let (tx, mut rx) = mpsc::unbounded_channel();
            client.document(doc, "auto", "zh", true, tx).await.unwrap();
            let mut saved = false;
            while let Some(item) = rx.recv().await {
                if let Event::File(result, failed) = item {
                    assert!(
                        failed.is_empty()
                            && result.contains("【译】")
                            && result.contains("Hello world")
                    );
                    data::save_text(&target, &result, false).unwrap();
                    assert!(data::save_text(&target, &result, false).is_err());
                    saved = true;
                }
            }
            assert!(saved);
        }
        println!("documents: markdown and SRT, bilingual output and save protection OK");
        let model = client
            .call(
                Method::PUT,
                "/api/models/current",
                Some(json!({"quant":"Q4_K_M"})),
            )
            .await
            .unwrap();
        assert_eq!(model["current"], "Q4_K_M");
        assert!(
            client
                .call(Method::DELETE, "/api/models/Q4_K_M", None)
                .await
                .is_err()
        );
        println!("models: switch and active model protection OK");
    });
}
