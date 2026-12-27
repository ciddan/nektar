//! That a training has come to a checkpoint: with its sample pictures here, so that the user, or the
//! model when it was asked to, can stop it when it is good enough already.

use std::sync::Arc;

use serde_json::json;

use super::{keep, note, time_text};
use crate::App;
use crate::runpod::room::{More, outlook};
use crate::runpod::settings;
use crate::store::{Error, FileKind, Rental, checkpoint_key};

/// Keeps a note of each checkpoint there is news of, if Settings wants them.
pub(super) async fn tell(app: &Arc<App>, rental: &Rental, now: i64) -> Result<(), Error> {
    if !settings(&app.config).checkpoint_notes {
        return Ok(());
    }
    let reached = app.store.run(move |store| store.checkpoints_to_tell(now));
    let reached = reached.await?;
    if reached.is_empty() {
        return Ok(());
    }
    let outlook = outlook(app, rental, More::NONE).await?;
    for (training, step) in reached {
        let (ask, id) = (
            training.ask.clone().unwrap_or_default(),
            training.id.clone(),
        );
        let read = app
            .store
            .run(move |store| Ok((store.ask(&ask)?, store.training_files(&id)?)));
        let (Some(ask), files) = read.await? else {
            continue;
        };
        let samples = files
            .iter()
            .filter(|f| f.run == training.run && f.step == step && f.kind == FileKind::Sample)
            .count();
        let with = match samples {
            0 => String::new(),
            1 => " and its sample picture".to_owned(),
            n => format!(" and its {n} sample pictures"),
        };
        let (name, steps) = (&training.name, training.steps);
        // from the step it is at now, which is further
        let left = outlook.of_steps(steps.saturating_sub(training.step));
        let left = left.map(|(ms, cost)| (time_text(ms), format!("${cost:.2}")));
        let mut costs = String::new();
        if let Some((time, cost)) = &left {
            costs = format!(
                " The rest of it takes about {time} more, which costs about {cost}: stopping it \
                 now saves that."
            );
        }
        if let (Some(takes), Some(cost)) = (outlook.takes, outlook.cost) {
            let (time, cap) = (time_text(takes), rental.approved.cap_usd);
            costs.push_str(&format!(
                " All there is to train on the pod, with this one, takes about {time} more, by \
                 when the pod has cost about ${cost:.2}, of at most ${cap}."
            ));
        }
        let text = format!(
            "the training {name} has come to step {step} of {steps}, and goes on. Nektar has the \
             checkpoint{with}, which the user sees at this note.{costs} Tell them in a sentence, \
             with the time and the money left where they are known. If they \
             asked you to judge the samples, get them with training_samples and say what you see. \
             Only if they asked you beforehand to stop it at this step, or once it is good enough \
             and it is, stop it with stop_training: its checkpoints are kept, but it can't go on \
             from there. Otherwise that is theirs to say."
        );
        let mut shown = json!({
            "what": "checkpoint", "state": "ok",
            "said": format!("{name} is at step {step} of {steps}"),
            "training": training.id,
            "checkpoint": {"run": training.run, "step": step},
        });
        if let Some((time, cost)) = left {
            shown["left"] = json!(format!("About {time} and {cost} to go"));
        }
        let key = checkpoint_key(&training, step);
        keep(app, key, &ask, note(&text, true, shown)).await?;
    }
    Ok(())
}
