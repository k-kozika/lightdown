//! The Java side owns content URIs and the activity result. JNI calls run on
//! a blocking worker so Android's UI thread remains free to launch the picker.
use super::msg;
use anyhow::{Result, bail, ensure};
use jni::{
    JavaVM,
    objects::{JObject, JString, JValue},
    refs::Global,
};
use lightdown_app::Download;
use slint::android::AndroidApp;
use std::path::{Path, PathBuf};

async fn transfer(
    app: &AndroidApp,
    mode: &'static str,
    dir: &Path,
    names: Vec<String>,
) -> Result<Vec<String>> {
    let app = app.clone();
    let dir = dir.to_string_lossy().into_owned();
    let names = serde_json::to_string(&names)?;
    tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
        // SAFETY: AndroidApp provides a valid pointer to the running VM.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> Result<Vec<String>> {
            let raw_activity = app.activity_as_ptr().cast();
            // SAFETY: app keeps this global reference alive for the whole borrow.
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw_activity)? };
            let mode = env.new_string(mode)?;
            let dir = env.new_string(dir)?;
            let names = env.new_string(names)?;
            let response = env.call_method(
                &activity,
                jni::jni_str!("transfer"),
                jni::jni_sig!(
                    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                ),
                &[
                    JValue::Object(&mode),
                    JValue::Object(&dir),
                    JValue::Object(&names),
                ],
            )?;
            let response = env.cast_local::<JString>(response.l()?)?;
            let json = response.try_to_string(env)?;
            if json == "picker_busy" {
                bail!(msg::PICKER_BUSY)
            }
            if let Some(err) = json.strip_prefix("error:") {
                bail!("{err}")
            }
            Ok(serde_json::from_str(&json)?)
        })
    })
    .await?
}

pub async fn pick(app: &AndroidApp, dir: &Path, folder: bool) -> Result<Vec<(String, PathBuf)>> {
    let names = transfer(app, if folder { "folder" } else { "files" }, dir, vec![]).await?;
    Ok(names
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, dir.join(i.to_string())))
        .collect())
}

pub async fn save(app: &AndroidApp, dir: &Path, plan: &Download) -> Result<()> {
    let files = plan.files.iter().map(|e| e.name.clone()).collect();
    let saved = transfer(
        app,
        if plan.collection { "tree" } else { "file" },
        dir,
        files,
    )
    .await?;
    ensure!(saved.len() == plan.files.len(), msg::SAVE_CANCELLED);
    Ok(())
}
