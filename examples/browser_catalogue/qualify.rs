// Copyright 2026 yungSNAT
// SPDX-License-Identifier: Apache-2.0

//! The qualification run and the page-side scripts it sends.

use super::*;

const NEW_DOCUMENT: &str = r##"window.measurement={longTasks:[],frames:[],firstCard:null};new PerformanceObserver(list=>measurement.longTasks.push(...list.getEntries().map(e=>e.duration))).observe({type:'longtask',buffered:true});let last;function frame(t){if(last&&measurement.frames.length<1000)measurement.frames.push(t-last);last=t;if(!measurement.firstCard&&document.querySelector('#grid > .card'))measurement.firstCard=performance.now();if(measurement.frames.length<1000||!measurement.firstCard)requestAnimationFrame(frame);}requestAnimationFrame(frame);"##;
const LOADED: &str = r##"typeof state!=="undefined" && state.loadedSellers===10 && document.querySelector("#grid")?.getAttribute("aria-busy")==="false" && !!document.querySelector("#grid > .card")"##;
const WARM_LOADED: &str = r##"window.measurement && typeof state!=="undefined" && state.loadedSellers===10 && document.querySelector("#grid")?.getAttribute("aria-busy")==="false" && !!document.querySelector("#grid > .card")"##;
const MEASUREMENT: &str = r##"({viewport:[innerWidth,innerHeight],complete_ms:performance.now(),raw:[...state.shardAlbums.values()].reduce((n,a)=>n+a.length,0),selected:state.albums.length,filtered:state.filtered.length,loadedSellers:state.loadedSellers,failedShards:state.failedShards,rendered:document.querySelectorAll('#grid > .card').length,first_card_ms:measurement.firstCard,long_tasks_ms:measurement.longTasks})"##;
const INITIAL_FOCUS: &str = r##"({stops:document.querySelectorAll('#grid > .card[tabindex="0"]').length,scrollY,cursor:state.view.cursor,first:[...document.querySelectorAll('#grid > .card')].slice(0,3).map(c=>({tab:c.getAttribute('tabindex'),pos:c.getAttribute('aria-posinset')}))})"##;

pub(super) fn qualify(d: &mut Driver, options: &Options, result: &mut Value) -> Outcome<()> {
    let run = d.run.clone();
    let downloads = d.downloads.clone();
    let data = run.join("data");
    d.generate(&options.generator, &data)?;
    let port = TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port()
        .to_string();
    // The CLI requires a nonzero port. A bind race fails this run rather than reusing a server.
    let serving = Regex::new(r"(?i)serving on (http://127\.0\.0\.1:\d+/)").expect("pattern");
    let lamp_args = [
        OsStr::new("--data"),
        data.as_os_str(),
        OsStr::new("serve"),
        OsStr::new("--port"),
        OsStr::new(&port),
        OsStr::new("--no-browser"),
    ];
    let origin = d.launch(options.lamp.as_os_str(), &lamp_args, &serving)?;
    let profile = run.join("browser-profile");
    fs::create_dir(&profile)?;
    let mut user_data = OsString::from("--user-data-dir=");
    user_data.push(&profile);
    let mut browser_args: Vec<OsString> = [
        "--headless=new",
        "--disable-dev-shm-usage",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--disable-extensions",
        "--no-first-run",
        "--remote-debugging-port=0",
    ]
    .map(OsString::from)
    .into();
    browser_args.extend([user_data, "about:blank".into()]);
    let listening = Regex::new(r"DevTools listening on (ws://\S+)").expect("pattern");
    let endpoint = d.launch(&options.browser, &browser_args, &listening)?;
    let deadline = d.deadline;
    let cdp = d
        .cdp
        .insert(Cdp::connect(&endpoint, origin.clone(), deadline)?);
    result["browser"] = cdp.call("Browser.getVersion", json!({}), None)?;

    for repetition in 1..=options.repeats {
        let mut previous_export: Option<(PathBuf, Value)> = None;
        for (width, height) in [(1440, 900), (390, 844)] {
            let context = cdp.call("Target.createBrowserContext", json!({}), None)?;
            let context_id = &context["browserContextId"];
            cdp.call(
                "Browser.setDownloadBehavior",
                json!({"behavior": "allowAndName", "downloadPath": text(&downloads)?, "eventsEnabled": true, "browserContextId": context_id}),
                None,
            )?;
            let target = cdp.call(
                "Target.createTarget",
                json!({"url": "about:blank", "browserContextId": context_id}),
                None,
            )?;
            let attached = cdp.call(
                "Target.attachToTarget",
                json!({"targetId": target["targetId"], "flatten": true}),
                None,
            )?;
            let session = attached["sessionId"]
                .as_str()
                .ok_or_else(|| fail("Target.attachToTarget returned no sessionId"))?
                .to_string();
            let session = session.as_str();
            for domain in ["Page", "Runtime", "Performance"] {
                cdp.call(&format!("{domain}.enable"), json!({}), Some(session))?;
            }
            cdp.call(
                "Fetch.enable",
                json!({"patterns": [{"urlPattern": "*", "requestStage": "Request"}]}),
                Some(session),
            )?;
            cdp.call(
                "Emulation.setDeviceMetricsOverride",
                json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false}),
                Some(session),
            )?;
            cdp.call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": NEW_DOCUMENT}),
                Some(session),
            )?;
            cdp.call("Page.navigate", json!({"url": origin}), Some(session))?;
            cdp.wait_true(session, LOADED, "100k catalogue load", LOAD_TIMEOUT)?;
            let mut measurement = cdp.evaluate(session, MEASUREMENT)?;
            ensure(measurement.is_object(), "measurement is an object")?;
            ensure_eq(&measurement["raw"], &json!(100000), "raw records")?;
            ensure_eq(&measurement["loadedSellers"], &json!(10), "loaded sellers")?;
            ensure_eq(&measurement["failedShards"], &json!([]), "failed shards")?;
            ensure(
                finite(&measurement["first_card_ms"]),
                "first card time was observed",
            )?;
            cdp.frames(session)?;
            measurement["initial_focus_state"] = cdp.evaluate(session, INITIAL_FOCUS)?;
            measurement["repetition"] = json!(repetition);
            measurement["cache"] = json!("fresh browser context; OS/server caches uncontrolled");
            let filtered = measurement["filtered"].clone();
            result["runs"]
                .as_array_mut()
                .expect("runs array")
                .push(measurement);

            // A warm reload is measured independently before any saved-field edits.
            cdp.evaluate(session, "window.measurement=null")?;
            cdp.call("Page.reload", json!({"ignoreCache": false}), Some(session))?;
            cdp.wait_true(session, WARM_LOADED, "warm catalogue load", LOAD_TIMEOUT)?;
            let warm = cdp.evaluate(
                session,
                "({complete_ms:performance.now(),first_card_ms:measurement.firstCard,long_tasks_ms:measurement.longTasks})",
            )?;
            let warm_first_card = finite(&warm["first_card_ms"]);
            last_run(result)["warm_reload"] = warm;
            ensure(warm_first_card, "warm first card time was observed")?;

            cdp.key(session, "Tab")?;
            let skip = cdp.evaluate(
                session,
                r##"({tag:document.activeElement.tagName,id:document.activeElement.id,href:document.activeElement.getAttribute("href"),scrollY})"##,
            )?;
            last_run(result)["native_entry"] = json!([skip]);
            ensure_eq(
                &skip["href"],
                &json!("#grid"),
                "Tab reaches the #grid skip link",
            )?;
            cdp.key(session, "Enter")?;
            cdp.key(session, "Tab")?;
            let entered = cdp.focus_state(session)?;
            let native_entry = |result: &mut Value, state: &Value| {
                last_run(result)["native_entry"]
                    .as_array_mut()
                    .expect("native entry list")
                    .push(state.clone());
            };
            native_entry(result, &entered);
            ensure_eq(
                &entered["activeCard"],
                &json!(true),
                "Enter then Tab focuses the active card",
            )?;
            cdp.key(session, "ArrowRight")?;
            let advanced = cdp.focus_state(session)?;
            native_entry(result, &advanced);
            ensure_eq(
                &advanced["pos"],
                &json!(entered["pos"].as_f64().map(|pos| pos + 1.0)),
                "ArrowRight advances one card",
            )?;
            cdp.key(session, "Home")?;
            if let Some((path, backup)) = &previous_export {
                ensure_eq(
                    &cdp.upload(session, path)?,
                    &json!("Imported 4 saved fields. Existing values were kept."),
                    "import of the previous context's export",
                )?;
                let (_, immediate) = cdp.download(session, &downloads)?;
                ensure_entries(
                    &immediate["entries"],
                    &backup["entries"],
                    "immediate export matches the previous context's export",
                )?;
                last_run(result)["roundtrip_verified_before_edits"] = json!(true);
            }

            // Set an explicit keyboard-test starting viewport; retain the initial anchoring observation above.
            cdp.evaluate(session, "window.scrollTo(0,0)")?;
            cdp.frames(session)?;
            cdp.evaluate(
                session,
                r##"document.querySelector('#grid > .card[tabindex="0"]').focus()"##,
            )?;
            let mut positions = Vec::new();
            for (pressed, expected) in [
                ("ArrowRight", json!(2)),
                ("End", filtered.clone()),
                ("Home", json!(1)),
            ] {
                cdp.key(session, pressed)?;
                let focus = cdp.focus_state(session)?;
                ensure_eq(
                    &focus["stops"],
                    &json!(1),
                    &format!("{pressed}: one tab stop"),
                )?;
                ensure_eq(
                    &focus["connected"],
                    &json!(true),
                    &format!("{pressed}: focus connected"),
                )?;
                ensure_eq(
                    &focus["activeCard"],
                    &json!(true),
                    &format!("{pressed}: active card focused"),
                )?;
                ensure_eq(&focus["pos"], &expected, &format!("{pressed}: position"))?;
                ensure_eq(&focus["size"], &filtered, &format!("{pressed}: set size"))?;
                let mut position = Map::new();
                position.insert("pressed".into(), json!(pressed));
                position.extend(focus.as_object().cloned().unwrap_or_default());
                positions.push(Value::Object(position));
            }
            cdp.evaluate(
                session,
                r##"document.querySelector("#grid > .card .fav-btn").focus();window.scrollTo(0,document.documentElement.scrollHeight)"##,
            )?;
            cdp.frames(session)?;
            let rescued = cdp.evaluate(
                session,
                r##"({connected:document.activeElement.isConnected,safe:document.activeElement.matches(".fav-btn, #grid")})"##,
            )?;
            ensure_eq(
                &rescued["connected"],
                &json!(true),
                "recycled focus stays connected",
            )?;
            ensure_eq(&rescued["safe"], &json!(true), "recycled focus is safe")?;
            cdp.evaluate(session, "window.scrollTo(0,0)")?;
            cdp.frames(session)?;
            cdp.evaluate(
                session,
                r##"document.querySelector("#grid > .card").focus()"##,
            )?;
            cdp.key(session, "Home")?;
            cdp.key(session, "p")?;
            cdp.wait_true(
                session,
                r##"document.querySelector("#album-preview").open && document.querySelector("#album-preview").contains(document.activeElement)"##,
                "preview focus",
                WAIT_TIMEOUT,
            )?;
            cdp.evaluate(
                session,
                r##"document.querySelector('#preview-notes').value='Fabricated offline note';document.querySelector('#preview-tags').value='synthetic';document.querySelector('#preview-collection').value='Fixture';document.querySelector('#preview-form').requestSubmit()"##,
            )?;
            ensure_eq(
                &cdp.evaluate(
                    session,
                    r##"document.querySelector("#preview-save-status").textContent"##,
                )?,
                &json!("Saved."),
                "preview save status",
            )?;
            cdp.evaluate(
                session,
                r##"document.querySelector("#preview-close").click()"##,
            )?;
            cdp.frames(session)?;
            ensure_eq(
                &cdp.focus_state(session)?["activeCard"],
                &json!(true),
                "preview close returns focus to the active card",
            )?;

            let missing = run.join(format!("browser-missing-{width}.json"));
            fs::write(
                &missing,
                json!({"format": "diogeneslamp", "version": 1, "entries": [{"kind": "note", "id": UNRESOLVED, "value": "Fabricated unavailable listing"}]}).to_string(),
            )?;
            cdp.upload(session, &missing)?;
            let (exported_path, exported) = cdp.download(session, &downloads)?;
            ensure_eq(&exported["format"], &json!("diogeneslamp"), "backup format")?;
            ensure_eq(&exported["version"], &json!(1), "backup version")?;
            ensure_eq(
                &exported["catalogue_status"],
                &json!("complete"),
                "backup catalogue status",
            )?;
            ensure(
                exported["unresolved_ids"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&json!(UNRESOLVED))),
                "backup keeps the unresolved id",
            )?;
            let entries = &exported["entries"];
            ensure_eq(
                &json!(entries.as_array().map(Vec::len)),
                &json!(4),
                "exported entry count",
            )?;
            let mut saved_ids: Vec<&Value> = entries
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| &entry["id"])
                .filter(|id| id.as_str() != Some(UNRESOLVED))
                .collect();
            saved_ids.sort_by_key(|id| id.to_string());
            saved_ids.dedup();
            ensure(
                saved_ids.len() == 1,
                "the 3 saved fields belong to one listing",
            )?;
            let saved_id = saved_ids[0];
            let expected = json!([
                {"kind": "note", "id": UNRESOLVED, "value": "Fabricated unavailable listing"},
                {"kind": "collection", "id": saved_id, "value": "Fixture"},
                {"kind": "tags", "id": saved_id, "value": ["synthetic"]},
                {"kind": "note", "id": saved_id, "value": "Fabricated offline note"},
            ]);
            ensure_entries(entries, &expected, "exported saved fields")?;
            if let Some((_, backup)) = &previous_export {
                ensure_entries(
                    entries,
                    &backup["entries"],
                    "export matches the previous context's export",
                )?;
            }
            ensure_eq(
                &cdp.upload(session, &exported_path)?,
                &json!(NONE_IMPORTED),
                "reimporting the export adds nothing",
            )?;
            let metrics = cdp.call("Performance.getMetrics", json!({}), Some(session))?;
            let heap = metrics["metrics"].as_array().and_then(|metrics| {
                metrics
                    .iter()
                    .find(|metric| metric["name"] == "JSHeapUsedSize")
            });
            let frames = cdp.evaluate(session, "measurement.frames")?;
            let measurement = last_run(result);
            if let Some(heap) = heap {
                measurement["renderer_js_heap_used_bytes"] = heap["value"].clone();
            }
            measurement["focus"] = Value::Array(positions);
            measurement["recycled_focus"] = rescued;
            measurement["saved_fields"] = entries.clone();
            measurement["unresolved_ids"] = exported["unresolved_ids"].clone();
            measurement["frame_intervals_ms"] = frames;

            if options.benchmark && repetition == 1 && width == 390 {
                measurement["large_backups"] = json!([]);
                for count in [1000, 10000] {
                    let notes: Vec<Value> = (0..count)
                        .map(|i| json!({"kind": "note", "id": (800_000_000_000_000_u64 + i).to_string(), "value": format!("Fabricated saved note {i}")}))
                        .collect();
                    let file = run.join(format!("backup-{count}.json"));
                    fs::write(
                        &file,
                        json!({"format": "diogeneslamp", "version": 1, "entries": notes})
                            .to_string(),
                    )?;
                    let started = Instant::now();
                    let status = cdp.upload(session, &file)?;
                    let import_ms = started.elapsed().as_secs_f64() * 1000.0;
                    let (_, roundtrip) = cdp.download(session, &downloads)?;
                    let import_export_ms = started.elapsed().as_secs_f64() * 1000.0;
                    let mut all = entries.as_array().cloned().unwrap_or_default();
                    all.extend(notes);
                    ensure_entries(
                        &roundtrip["entries"],
                        &Value::Array(all),
                        &format!("{count}-note backup round trip"),
                    )?;
                    ensure_eq(
                        &cdp.upload(session, &file)?,
                        &json!(NONE_IMPORTED),
                        &format!("reimporting the {count}-note backup adds nothing"),
                    )?;
                    last_run(result)["large_backups"]
                        .as_array_mut()
                        .expect("large backup list")
                        .push(json!({"entries": count, "status": status, "import_ms": import_ms, "import_export_ms": import_export_ms, "exact_roundtrip": true}));
                }
            }
            previous_export = Some((exported_path, exported));
            cdp.call(
                "Target.disposeBrowserContext",
                json!({"browserContextId": context["browserContextId"]}),
                None,
            )?;
        }
    }

    let runs = result["runs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let distribution: Vec<Value> = [1440, 390]
        .into_iter()
        .map(|width| {
            let samples: Vec<&Value> = runs
                .iter()
                .filter(|run| run["viewport"][0] == width)
                .collect();
            json!({
                "width": width,
                "fresh_complete_ms": summarize(samples.iter().map(|run| run["complete_ms"].clone()).collect()),
                "warm_complete_ms": summarize(samples.iter().map(|run| run["warm_reload"]["complete_ms"].clone()).collect()),
            })
        })
        .collect();
    result["distribution"] = Value::Array(distribution);
    Ok(())
}
