//! The LoRAs a workflow takes: found by its base model, listed and switched on.

use super::*;

#[tokio::test]
async fn the_model_lists_only_the_names_of_the_loras_a_slot_takes() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let file = json!({"skill": "Portraits", "file": "portrait.json", "names_only": true});
    nektar.flm.call_tool("find_loras", file.clone());
    let mut narrowed = file.clone();
    narrowed["query"] = json!("jenny");
    nektar.flm.call_tool("find_loras", narrowed);
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools = sent["tools"].to_string();
    assert!(tools.contains("names_only"), "{tools}");
    let answers = tool_answers(&nektar);
    // only Krea 2's that ComfyUI has, by name, the workflow's own marked
    assert_eq!(
        answers[1],
        "The names of the LoRAs for Krea 2:\n- CrunchyBanana_Character_Jenny2\n- \
         FieldHush_SoloLoRA_Kr2v1 (the workflow's own)\nSearch without names_only to learn what \
         one is: its trigger words, tags and notes.\nGive the slot loras a LoRA by its name, \
         with a strength: {\"name\": 0.8}. Write the trigger words of a LoRA you switch on into \
         the prompt."
    );
    assert!(
        answers[2].starts_with(
            "The names of the LoRAs for Krea 2 that match \"jenny\":\n- \
             CrunchyBanana_Character_Jenny2\n"
        ),
        "{}",
        answers[2]
    );
    // the names come from the list Nektar keeps: LoraManager isn't searched
    let asks = comfy.state.lock().unwrap().lora_asks.clone();
    assert!(!asks.iter().any(|ask| ask.contains("search=")), "{asks:?}");
}

#[tokio::test]
async fn the_model_finds_a_lora_of_the_workflow_s_base_model_and_switches_it_on() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    without_memories(&nektar).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    let with = |more: Value| {
        let mut args = file.clone();
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar
        .flm
        .call_tool("find_loras", with(json!({"query": "jenny"})));
    for loras in [
        json!({"CrunchyBanana_Character_Jenny2": 0.8}),
        json!({"ZIMAGE_jenny_zit": 1}),
        json!({"jeny": 1}),
    ] {
        nektar.flm.call_tool(
            "generate_image",
            with(json!({"wait": true, "slots": {"loras": loras}})),
        );
    }
    turn_with_calls(&nektar).await;

    let sent = last_with_tools(&nektar);
    let tools: Vec<&str> = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        tools,
        [
            "use_skill",
            "read_skill_file",
            "generate_image",
            "find_loras",
            "comfy_nodes"
        ]
    );
    let answers = tool_answers(&nektar);
    // the slot says it takes others, found with find_loras
    assert!(
        answers[0].contains(
            "loras (LoRAs to switch on, each by name with a strength from -5 to 5, the others \
             off ({} for none): its own FieldHush_SoloLoRA_Kr2v1, or others of its base model \
             that find_loras finds)"
        ),
        "{}",
        answers[0]
    );
    // only Krea 2's, and only those ComfyUI has: the one LoraManager knows no base model of,
    // and the one for ZImageTurbo, aren't found
    assert_eq!(
        answers[1],
        "The LoRAs for Krea 2 that match \"jenny\":\n- CrunchyBanana_Character_Jenny2 (\"[KREA2] \
         Fictional Character - Jenny\", Krea 2, in krea 2/fictional). Trigger words: woman. \
         Tags: woman, character. Usage tips: strength 0.8. Notes: Best in close ups.\nGive the \
         slot loras a LoRA by its name, with a strength: {\"name\": 0.8}. Write the trigger \
         words of a LoRA you switch on into the prompt."
    );
    let asks = comfy.state.lock().unwrap().lora_asks.clone();
    assert!(
        asks.contains(
            &"page_size=100&search=jenny&fuzzy_search=true&search_tags=true&base_model=Krea+2"
                .to_owned()
        ),
        "{asks:?}"
    );

    // set, it goes on the end of the stacker's list, on
    assert!(
        answers[2].starts_with("Made 1 picture with portrait.json"),
        "{}",
        answers[2]
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(prompts.len(), 1);
    let stacker = &prompts[0]["prompt"]["64"]["inputs"];
    assert_eq!(
        stacker["loras"]["__value__"],
        json!([
            {"name": "FieldHush_SoloLoRA_Kr2v1", "strength": 1, "active": false,
             "expanded": false, "clipStrength": 1, "selected": false, "locked": false},
            {"name": "CrunchyBanana_Character_Jenny2", "strength": 0.8, "active": true,
             "expanded": false, "clipStrength": 0.8, "selected": false, "locked": false},
        ])
    );
    assert_eq!(
        stacker["text"],
        "<lora:CrunchyBanana_Character_Jenny2:0.80>"
    );

    // one for another base model, and a name a little off, are refused with the closest
    assert_eq!(
        answers[3],
        "Error: ComfyUI has no LoRA \"ZIMAGE_jenny_zit\" for Krea 2. The closest are \
         CrunchyBanana_Character_Jenny2. find_loras searches them."
    );
    assert_eq!(
        answers[4],
        "Error: ComfyUI has no LoRA \"jeny\" for Krea 2. The closest are \
         CrunchyBanana_Character_Jenny2. find_loras searches them."
    );
}

#[tokio::test]
async fn a_lora_added_in_comfyui_since_its_lists_were_kept_is_taken() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let make = |loras: Value| {
        nektar.flm.call_tool(
            "generate_image",
            json!({"skill": "Portraits", "file": "portrait.json", "wait": true,
                   "slots": {"loras": loras}}),
        );
    };
    let settings = json!({"model": "qwen3.6-hauhau:35b-a3b", "web": false});

    // a first picture: ComfyUI's lists are asked, and kept
    make(json!({"CrunchyBanana_Character_Jenny2": 0.8}));
    let first = question("q1", None, "Jenny in a field");
    whole_turn(&nektar, turn_request("chat", first, "r1", settings.clone())).await;
    let answers = tool_answers(&nektar);
    assert!(answers[1].starts_with("Made 1 picture"), "{answers:?}");
    let asked = {
        let state = comfy.state.lock().unwrap();
        (state.info_asks, state.lora_asks.len())
    };

    // the user adds a LoRA in ComfyUI; the model, finding it, sets it: it's in neither list
    // kept, so they're asked again
    {
        let mut state = comfy.state.lock().unwrap();
        state
            .added_loras
            .push("krea 2/Meadow_Kr2.safetensors".to_owned());
        state.loras.as_mut().unwrap().push(
            json!({"file_name": "Meadow_Kr2", "model_name": "Meadow", "base_model": "Krea 2",
                   "folder": "krea 2", "tags": [], "civitai": {}, "notes": "",
                   "usage_tips": "{}", "exclude": false}),
        );
    }
    make(json!({"Meadow_Kr2": 0.6}));
    let second = question("q2", Some("r1"), "Now in a meadow");
    whole_turn(
        &nektar,
        turn_request("chat", second, "r2", settings.clone()),
    )
    .await;
    let answers = tool_answers(&nektar);
    assert!(
        answers.last().unwrap().starts_with("Made 1 picture"),
        "{answers:?}"
    );
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[1]["prompt"]["64"]["inputs"]["text"],
        "<lora:Meadow_Kr2:0.60>"
    );
    let state = comfy.state.lock().unwrap();
    assert_eq!(state.info_asks, asked.0 + 1);
    assert_eq!(state.lora_asks.len(), asked.1 + 1);
}

#[tokio::test]
async fn without_lora_manager_find_loras_gives_comfyui_s_lora_files_unfiltered() {
    let (nektar, comfy) =
        nektar_with_workflow_of(lora_workflow(&["FieldHush_SoloLoRA_Kr2v1"])).await;
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    let mut find = file.clone();
    find["query"] = json!("jenny");
    nektar.flm.call_tool("find_loras", find);
    let mut make = file.clone();
    make["wait"] = json!(true);
    make["slots"] = json!({"loras": {"ZIMAGE_jenny_zit": 0.5}});
    nektar.flm.call_tool("generate_image", make);
    turn_with_calls(&nektar).await;

    let answers = tool_answers(&nektar);
    let (why, found) = answers[1].split_once('\n').unwrap();
    assert!(
        why.starts_with("LoraManager didn't answer: ")
            && why.ends_with(
                ", so Nektar can't say which LoRAs fit the workflow's base model, nor what they \
                 are: these are the names of LoRA files ComfyUI has, not filtered. Use one only \
                 if its name or the skill says it fits."
            ),
        "{why}"
    );
    assert_eq!(
        found,
        "LoRA files that match \"jenny\":\n- CrunchyBanana_Character_Jenny2\n- \
         ZIMAGE_jenny_zit\n- mystery_jenny\nGive the slot loras a LoRA by its name, with a \
         strength: {\"name\": 0.8}. Write the trigger words of a LoRA you switch on into the \
         prompt."
    );
    // any LoRA ComfyUI has is taken
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["64"]["inputs"]["text"],
        "<lora:ZIMAGE_jenny_zit:0.50>"
    );
}

#[tokio::test]
async fn a_workflow_without_loras_of_its_own_goes_by_the_base_model_its_description_names() {
    let file = json!({"skill": "Portraits", "file": "portrait.json"});
    let mut make = file.clone();
    make["wait"] = json!(true);
    make["slots"] = json!({"loras": {"FieldHush_SoloLoRA_Kr2v1": 1}});

    // no line: no base model, so nothing to choose from
    let (nektar, comfy) = nektar_with_workflow_of(lora_workflow(&[])).await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool("find_loras", file.clone());
    nektar.flm.call_tool("generate_image", make.clone());
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    assert!(
        answers[0].contains(
            "loras (LoRAs to switch on, each by name with a strength from -5 to 5 ({} for \
             none): those of its base model that find_loras finds)"
        ),
        "{}",
        answers[0]
    );
    assert_eq!(
        answers[1],
        "The slot loras takes only the workflow's own LoRAs (it names none): the workflow's \
         base model isn't known: its file's description has no line \"Base model: …\", and \
         LoraManager doesn't know the base model of a LoRA the workflow names. The user can add \
         that line to the description."
    );
    assert!(
        answers[2].starts_with(
            "Error: The slot loras has no LoRA \"FieldHush_SoloLoRA_Kr2v1\", and takes no \
             others: the workflow's base model isn't known"
        ),
        "{}",
        answers[2]
    );
    assert!(comfy.state.lock().unwrap().prompts.is_empty());

    // with the line, Krea 2's
    let (nektar, comfy) = nektar_with_workflow_described(
        lora_workflow(&[]),
        "Pictures of people.\nBase model: Krea 2",
    )
    .await;
    comfy.state.lock().unwrap().loras = Some(lora_manager_list());
    nektar
        .flm
        .call_tool("use_skill", json!({"name": "Portraits"}));
    nektar.flm.call_tool("find_loras", file.clone());
    nektar.flm.call_tool("generate_image", make);
    turn_with_calls(&nektar).await;
    let answers = tool_answers(&nektar);
    let names: Vec<&str> = answers[1]
        .lines()
        .filter_map(|line| line.strip_prefix("- ")?.split(' ').next())
        .collect();
    assert_eq!(
        names,
        ["FieldHush_SoloLoRA_Kr2v1", "CrunchyBanana_Character_Jenny2"]
    );
    assert!(
        answers[1].starts_with("The LoRAs for Krea 2:\n"),
        "{}",
        answers[1]
    );
    assert!(answers[2].starts_with("Made 1 picture"), "{}", answers[2]);
    let prompts = comfy.state.lock().unwrap().prompts.clone();
    assert_eq!(
        prompts[0]["prompt"]["64"]["inputs"]["text"],
        "<lora:FieldHush_SoloLoRA_Kr2v1:1.00>"
    );
}
