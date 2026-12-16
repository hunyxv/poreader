//! Thin bridge between the Dioxus UI and the native audio engine.
//! The same JSON command protocol is used by the Swift (iOS), Kotlin (Android) and fake
//! (host/desktop) backends.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::models::{Book, Checkpoint};
use crate::storage;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayerState {
    pub status: String,
    pub book_id: String,
    pub index: usize,
    pub position: f64,
    pub duration: f64,
    pub speed: f64,
    pub finished: bool,
    pub title: String,
    pub book_title: String,
    pub chapter_count: usize,
    pub sleep_mode: String,
    pub sleep_remaining: f64,
    pub output_type: String,
    pub output_name: String,
    pub interrupted: bool,
    #[serde(default)]
    pub events: Vec<NativeEvent>,
}

impl PlayerState {
    pub fn idle() -> Self {
        Self {
            speed: 1.0,
            sleep_mode: "off".to_string(),
            ..Default::default()
        }
    }

    pub fn has_queue(&self) -> bool {
        !self.book_id.is_empty()
    }

    /// True when the pause button should be shown (including the brief loading state).
    pub fn is_playing(&self) -> bool {
        self.status == "playing" || self.status == "loading"
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct NativeEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub path: Option<String>,
    pub name: Option<String>,
    pub message: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub book_id: String,
    pub book_title: String,
    pub title: String,
    pub path: String,
    pub cover_path: Option<String>,
    pub chapter_index: usize,
    pub chapter_count: usize,
}

/// Build the native playback queue for a book. Chapters without a readable file are skipped.
pub fn queue_for_book(base: &std::path::Path, book: &Book) -> Vec<QueueItem> {
    let dir = storage::book_dir(base, &book.id);
    let cover_path = storage::cover_path(base, book).map(|p| p.to_string_lossy().into_owned());
    let total = book.chapters.len();
    let mut queue = Vec::new();
    for (i, ch) in book.chapters.iter().enumerate() {
        let abs = dir.join(&ch.file);
        queue.push(QueueItem {
            book_id: book.id.clone(),
            book_title: book.title.clone(),
            title: format!("第{}集 · {}", i + 1, ch.title),
            path: abs.to_string_lossy().into_owned(),
            cover_path: cover_path.clone(),
            chapter_index: i,
            chapter_count: total,
        });
    }
    queue
}

pub fn send_command(cmd: &str, mut payload: Value) -> Result<Value, String> {
    let obj = payload
        .as_object_mut()
        .ok_or_else(|| "内部错误：命令参数必须是对象".to_string())?;
    obj.insert("cmd".to_string(), Value::String(cmd.to_string()));
    let raw = backend::command_raw(payload.to_string())?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|e| format!("播放器返回了无效数据：{e}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("播放器操作失败")
            .to_string();
        return Err(msg);
    }
    Ok(value)
}

pub fn poll() -> PlayerState {
    match backend::poll_raw().and_then(|raw| {
        serde_json::from_str::<PlayerState>(&raw).map_err(|e| format!("播放器状态解析失败：{e}"))
    }) {
        Ok(state) => state,
        Err(e) => {
            eprintln!("[poreader] poll failed: {e}");
            PlayerState::idle()
        }
    }
}

pub fn data_dir() -> Result<String, String> {
    backend::data_dir()
}

pub fn checkpoint() -> Option<Checkpoint> {
    let value = send_command("getCheckpoint", json!({})).ok()?;
    let cp = value.get("checkpoint")?;
    if cp.is_null() {
        return None;
    }
    serde_json::from_value::<Checkpoint>(cp.clone())
        .ok()
        .filter(|c| !c.book_id.is_empty())
}

pub fn load_queue(
    queue: &[QueueItem],
    index: usize,
    position: f64,
    autoplay: bool,
    finished: bool,
) -> Result<(), String> {
    send_command(
        "loadQueue",
        json!({
            "queue": queue,
            "index": index,
            "position": position,
            "autoplay": autoplay,
            "finished": finished,
        }),
    )
    .map(|_| ())
}

pub fn update_queue(queue: &[QueueItem]) -> Result<(), String> {
    send_command("updateQueue", json!({ "queue": queue })).map(|_| ())
}

pub fn play() -> Result<(), String> {
    send_command("play", json!({})).map(|_| ())
}

pub fn pause() -> Result<(), String> {
    send_command("pause", json!({})).map(|_| ())
}

pub fn seek(seconds: f64) -> Result<(), String> {
    send_command("seek", json!({ "position": seconds })).map(|_| ())
}

pub fn next() -> Result<(), String> {
    send_command("next", json!({})).map(|_| ())
}

pub fn prev() -> Result<(), String> {
    send_command("prev", json!({})).map(|_| ())
}

pub fn skip(delta: f64) -> Result<(), String> {
    send_command("skip", json!({ "delta": delta })).map(|_| ())
}

pub fn set_speed(speed: f64) -> Result<(), String> {
    send_command("setSpeed", json!({ "speed": speed })).map(|_| ())
}

pub fn set_sleep_timer(minutes: u32) -> Result<(), String> {
    send_command("setSleepTimer", json!({ "minutes": minutes })).map(|_| ())
}

pub fn set_sleep_chapter_end() -> Result<(), String> {
    send_command("setSleepChapterEnd", json!({})).map(|_| ())
}

pub fn cancel_sleep() -> Result<(), String> {
    send_command("cancelSleep", json!({})).map(|_| ())
}

pub fn pick_folder() -> Result<(), String> {
    send_command("pickFolder", json!({})).map(|_| ())
}

pub fn pick_cover(destination: &str, from_photos: bool) -> Result<(), String> {
    let cmd = if from_photos {
        "pickCoverPhoto"
    } else {
        "pickCoverFile"
    };
    send_command(cmd, json!({ "destination": destination })).map(|_| ())
}

#[cfg(target_os = "ios")]
#[allow(non_snake_case)]
mod backend {
    use std::sync::OnceLock;

    #[manganis::ffi("src/ios/plugin")]
    extern "Swift" {
        pub type PoreaderPlugin;
        pub fn dataDirectory(this: &PoreaderPlugin) -> String;
        pub fn pollState(this: &PoreaderPlugin) -> String;
        pub fn command(this: &PoreaderPlugin, json: String) -> String;
    }

    fn plugin() -> Result<&'static PoreaderPlugin, String> {
        static PLUGIN: OnceLock<Result<PoreaderPlugin, String>> = OnceLock::new();
        PLUGIN
            .get_or_init(|| PoreaderPlugin::new().map_err(|e| format!("加载原生播放器失败：{e}")))
            .as_ref()
            .map_err(|e| e.clone())
    }

    pub fn data_dir() -> Result<String, String> {
        dataDirectory(plugin()?).map_err(|e| e.to_string())
    }

    pub fn poll_raw() -> Result<String, String> {
        pollState(plugin()?).map_err(|e| e.to_string())
    }

    pub fn command_raw(json: String) -> Result<String, String> {
        command(plugin()?, json).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "android")]
#[allow(non_snake_case, dead_code)]
mod backend {
    use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
    use jni::JNIEnv;
    use std::sync::OnceLock;

    // This block is what tells `dx` to build the Kotlin plugin and link it into the APK.
    // The generated JNI lookup uses FindClass on a native thread, which cannot see app classes
    // on Android, so the actual calls below resolve the class through the Activity's ClassLoader.
    #[manganis::ffi("src/android")]
    extern "Kotlin" {
        pub type PoreaderPlugin;
        pub fn dataDirectory(this: &PoreaderPlugin) -> String;
        pub fn pollState(this: &PoreaderPlugin) -> String;
        pub fn command(this: &PoreaderPlugin, json: String) -> String;
    }

    static PLUGIN: OnceLock<Result<GlobalRef, String>> = OnceLock::new();

    fn plugin() -> Result<&'static GlobalRef, String> {
        PLUGIN
            .get_or_init(|| {
                manganis::android::with_activity(|env, activity| Some(create(env, activity)))
                    .unwrap_or_else(|| Err("无法连接 Android Activity".to_string()))
            })
            .as_ref()
            .map_err(|e| e.clone())
    }

    fn create(env: &mut JNIEnv<'_>, activity: &JObject<'_>) -> Result<GlobalRef, String> {
        let loader = env
            .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
            .map_err(|e| format!("无法获取 ClassLoader：{e}"))?
            .l()
            .map_err(|e| format!("无法获取 ClassLoader：{e}"))?;
        let class_name = env
            .new_string("dev.poreader.plugin.PoreaderPlugin")
            .map_err(|e| format!("无法创建类名：{e}"))?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&class_name)],
            )
            .map_err(|e| format!("无法加载 Android 播放器类：{e}"))?
            .l()
            .map_err(|e| format!("无法加载 Android 播放器类：{e}"))?;
        let class = JClass::from(class);
        let instance = env
            .new_object(
                &class,
                "(Landroid/app/Activity;)V",
                &[JValue::Object(activity)],
            )
            .map_err(|e| format!("无法创建 Android 播放器：{e}"))?;
        env.new_global_ref(&instance)
            .map_err(|e| format!("无法持有 Android 播放器：{e}"))
    }

    fn call_string(
        plugin: &GlobalRef,
        method: &str,
        arg: Option<String>,
    ) -> Result<String, String> {
        manganis::android::with_activity(|env, _activity| {
            let string_arg = match arg {
                Some(arg) => match env.new_string(arg) {
                    Ok(s) => Some(s),
                    Err(e) => return Some(Err(format!("无法传递命令：{e}"))),
                },
                None => None,
            };
            let args: Vec<JValue> = string_arg
                .as_ref()
                .map(|s| vec![JValue::Object(s)])
                .unwrap_or_default();
            let result = env.call_method(
                plugin.as_obj(),
                method,
                if args.is_empty() {
                    "()Ljava/lang/String;"
                } else {
                    "(Ljava/lang/String;)Ljava/lang/String;"
                },
                &args,
            );
            match result {
                Ok(value) => match value.l() {
                    Ok(obj) => match env.get_string(&JString::from(obj)) {
                        Ok(s) => Some(Ok(s.to_string_lossy().into_owned())),
                        Err(e) => Some(Err(format!("无法读取播放器返回值：{e}"))),
                    },
                    Err(e) => Some(Err(format!("无法读取播放器返回值：{e}"))),
                },
                Err(e) => Some(Err(format!("调用 Android 播放器失败：{e}"))),
            }
        })
        .unwrap_or_else(|| Err("无法连接 Android Activity".to_string()))
    }

    pub fn data_dir() -> Result<String, String> {
        call_string(plugin()?, "dataDirectory", None)
    }

    pub fn poll_raw() -> Result<String, String> {
        call_string(plugin()?, "pollState", None)
    }

    pub fn command_raw(json: String) -> Result<String, String> {
        call_string(plugin()?, "command", Some(json))
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod backend {
    //! Small simulated backend so the UI can be developed with `dx serve --desktop` and tested
    //! without native code. It deliberately implements only the command protocol.
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    #[derive(Clone)]
    struct FakeItem {
        book_id: String,
        book_title: String,
        title: String,
        path: String,
        cover_path: Option<String>,
    }

    struct Fake {
        data_dir: String,
        queue: Vec<FakeItem>,
        index: usize,
        anchor_pos: f64,
        anchor: Instant,
        playing: bool,
        speed: f64,
        finished: bool,
        sleep_mode: String,
        sleep_deadline: Option<Instant>,
        events: Vec<NativeEvent>,
        checkpoint: Option<Checkpoint>,
    }

    impl Fake {
        fn new() -> Self {
            let dir = std::env::var("POREADER_DEV_DIR").unwrap_or_else(|_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                format!("{home}/Library/Application Support/PoreaderDev")
            });
            Self {
                data_dir: dir,
                queue: Vec::new(),
                index: 0,
                anchor_pos: 0.0,
                anchor: Instant::now(),
                playing: false,
                speed: 1.0,
                finished: false,
                sleep_mode: "off".into(),
                sleep_deadline: None,
                events: Vec::new(),
                checkpoint: None,
            }
        }

        fn duration(&self) -> f64 {
            180.0
        }

        fn position(&self) -> f64 {
            if self.queue.is_empty() {
                return 0.0;
            }
            let d = self.duration();
            if self.finished {
                return d;
            }
            let p = self.anchor_pos
                + if self.playing {
                    self.anchor.elapsed().as_secs_f64() * self.speed
                } else {
                    0.0
                };
            p.clamp(0.0, d)
        }

        fn set_pos(&mut self, pos: f64) {
            self.anchor_pos = pos.max(0.0);
            self.anchor = Instant::now();
        }

        fn tick(&mut self) {
            if self.queue.is_empty() {
                return;
            }
            if self.sleep_mode == "minutes" {
                if let Some(deadline) = self.sleep_deadline {
                    if Instant::now() >= deadline {
                        self.sleep_mode = "off".into();
                        self.sleep_deadline = None;
                        self.playing = false;
                        self.set_pos(self.position());
                        self.events.push(NativeEvent {
                            kind: "sleepTimerFired".into(),
                            ..Default::default()
                        });
                        self.persist();
                    }
                }
            }
            if self.playing && self.position() >= self.duration() {
                if self.sleep_mode == "chapterEnd" {
                    self.sleep_mode = "off".into();
                    if self.index + 1 < self.queue.len() {
                        self.index += 1;
                    }
                    self.set_pos(0.0);
                    self.playing = false;
                    self.events.push(NativeEvent {
                        kind: "sleepTimerFired".into(),
                        ..Default::default()
                    });
                } else if self.index + 1 < self.queue.len() {
                    self.index += 1;
                    self.set_pos(0.0);
                } else {
                    self.finished = true;
                    self.playing = false;
                    self.set_pos(self.duration());
                    self.events.push(NativeEvent {
                        kind: "bookFinished".into(),
                        ..Default::default()
                    });
                }
                self.persist();
            }
        }

        fn persist(&mut self) {
            if let Some(item) = self.queue.get(self.index) {
                self.checkpoint = Some(Checkpoint {
                    book_id: item.book_id.clone(),
                    index: self.index,
                    position: self.position(),
                    finished: self.finished,
                    updated_at: storage::now_ms() as f64,
                });
            }
        }

        fn snapshot(&mut self, include_events: bool) -> PlayerState {
            self.tick();
            let item = self.queue.get(self.index);
            let status = if self.playing { "playing" } else { "paused" };
            let remaining = match self.sleep_mode.as_str() {
                "minutes" => self
                    .sleep_deadline
                    .map(|d| d.saturating_duration_since(Instant::now()).as_secs_f64())
                    .unwrap_or(0.0),
                "chapterEnd" => -1.0,
                _ => 0.0,
            };
            let events = if include_events {
                std::mem::take(&mut self.events)
            } else {
                Vec::new()
            };
            PlayerState {
                status: status.into(),
                book_id: item.map(|i| i.book_id.clone()).unwrap_or_default(),
                index: self.index,
                position: self.position(),
                duration: if self.queue.is_empty() {
                    0.0
                } else {
                    self.duration()
                },
                speed: self.speed,
                finished: self.finished,
                title: item.map(|i| i.title.clone()).unwrap_or_default(),
                book_title: item.map(|i| i.book_title.clone()).unwrap_or_default(),
                chapter_count: self.queue.len(),
                sleep_mode: self.sleep_mode.clone(),
                sleep_remaining: remaining,
                output_type: "speaker".into(),
                output_name: "模拟输出（Desktop）".into(),
                interrupted: false,
                events,
            }
        }

        fn apply(&mut self, v: &Value) -> Result<Value, String> {
            let cmd = v.get("cmd").and_then(Value::as_str).unwrap_or("");
            match cmd {
                "loadQueue" => {
                    let items: Vec<QueueItem> = serde_json::from_value(
                        v.get("queue").cloned().unwrap_or(Value::Array(vec![])),
                    )
                    .map_err(|e| format!("无效的播放队列：{e}"))?;
                    let index = v.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                    if items.is_empty() || index >= items.len() {
                        return Err("播放队列为空".into());
                    }
                    self.queue = items
                        .into_iter()
                        .map(|i| FakeItem {
                            book_id: i.book_id,
                            book_title: i.book_title,
                            title: i.title,
                            path: i.path,
                            cover_path: i.cover_path,
                        })
                        .collect();
                    self.index = index;
                    self.speed = v.get("speed").and_then(Value::as_f64).unwrap_or(self.speed);
                    self.finished = v.get("finished").and_then(Value::as_bool).unwrap_or(false);
                    self.set_pos(v.get("position").and_then(Value::as_f64).unwrap_or(0.0));
                    self.playing = v.get("autoplay").and_then(Value::as_bool).unwrap_or(false)
                        && !self.finished;
                    self.persist();
                }
                "updateQueue" => {
                    let items: Vec<QueueItem> = serde_json::from_value(
                        v.get("queue").cloned().unwrap_or(Value::Array(vec![])),
                    )
                    .map_err(|e| format!("无效的播放队列：{e}"))?;
                    let keep = self.index;
                    self.queue = items
                        .into_iter()
                        .map(|i| FakeItem {
                            book_id: i.book_id,
                            book_title: i.book_title,
                            title: i.title,
                            path: i.path,
                            cover_path: i.cover_path,
                        })
                        .collect();
                    self.index = keep.min(self.queue.len().saturating_sub(1));
                }
                "play" => {
                    if self.queue.is_empty() {
                        return Err("还没有可以播放的内容".into());
                    }
                    if self.finished {
                        self.index = 0;
                        self.set_pos(0.0);
                        self.finished = false;
                    } else {
                        self.set_pos(self.position());
                    }
                    self.playing = true;
                    self.persist();
                }
                "pause" => {
                    self.set_pos(self.position());
                    self.playing = false;
                    self.persist();
                }
                "toggle" => {
                    let playing = self.playing;
                    return self.apply(&json!({ "cmd": if playing { "pause" } else { "play" } }));
                }
                "seek" => {
                    let pos = v.get("position").and_then(Value::as_f64).unwrap_or(0.0);
                    self.set_pos(pos.clamp(0.0, self.duration()));
                    self.finished = false;
                    self.persist();
                }
                "skip" => {
                    let delta = v.get("delta").and_then(Value::as_f64).unwrap_or(0.0);
                    self.set_pos((self.position() + delta).clamp(0.0, self.duration()));
                    self.finished = false;
                    self.persist();
                }
                "next" => {
                    if self.queue.is_empty() {
                        return Err("还没有可以播放的内容".into());
                    }
                    if self.index + 1 >= self.queue.len() {
                        return Err("已经是最后一集".into());
                    }
                    self.index += 1;
                    self.set_pos(0.0);
                    self.playing = true;
                    self.finished = false;
                    self.persist();
                }
                "prev" => {
                    if self.queue.is_empty() {
                        return Err("还没有可以播放的内容".into());
                    }
                    if self.position() > 5.0 {
                        self.set_pos(0.0);
                        self.finished = false;
                    } else if self.index > 0 {
                        self.index -= 1;
                        self.set_pos(0.0);
                        self.finished = false;
                    } else {
                        self.set_pos(0.0);
                    }
                    self.playing = true;
                    self.persist();
                }
                "setSpeed" => {
                    let speed = v.get("speed").and_then(Value::as_f64).unwrap_or(1.0);
                    self.set_pos(self.position());
                    self.speed = speed.clamp(0.5, 3.0);
                }
                "setSleepTimer" => {
                    let minutes = v.get("minutes").and_then(Value::as_u64).unwrap_or(0);
                    if minutes == 0 {
                        self.sleep_mode = "off".into();
                        self.sleep_deadline = None;
                    } else {
                        self.sleep_mode = "minutes".into();
                        self.sleep_deadline =
                            Some(Instant::now() + Duration::from_secs(minutes * 60));
                    }
                }
                "setSleepChapterEnd" => {
                    self.sleep_mode = "chapterEnd".into();
                    self.sleep_deadline = None;
                }
                "cancelSleep" => {
                    self.sleep_mode = "off".into();
                    self.sleep_deadline = None;
                }
                "getCheckpoint" => {
                    return Ok(json!({ "ok": true, "checkpoint": self.checkpoint }));
                }
                "pickFolder" | "pickCoverPhoto" | "pickCoverFile" => {
                    return Err(
                        "桌面模拟模式不支持系统文件选择器，请在 iOS 设备/模拟器中使用".into(),
                    );
                }
                _ => return Err(format!("未知命令：{cmd}")),
            }
            Ok(json!({ "ok": true }))
        }
    }

    fn fake() -> &'static Mutex<Fake> {
        static FAKE: OnceLock<Mutex<Fake>> = OnceLock::new();
        FAKE.get_or_init(|| Mutex::new(Fake::new()))
    }

    pub fn data_dir() -> Result<String, String> {
        let mut f = fake().lock().map_err(|_| "模拟播放器锁失败".to_string())?;
        f.tick();
        std::fs::create_dir_all(&f.data_dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
        Ok(f.data_dir.clone())
    }

    pub fn poll_raw() -> Result<String, String> {
        let mut f = fake().lock().map_err(|_| "模拟播放器锁失败".to_string())?;
        let s = f.snapshot(true);
        serde_json::to_string(&s).map_err(|e| e.to_string())
    }

    pub fn command_raw(json: String) -> Result<String, String> {
        let v: Value = serde_json::from_str(&json).map_err(|e| format!("命令解析失败：{e}"))?;
        let mut f = fake().lock().map_err(|_| "模拟播放器锁失败".to_string())?;
        let res = f.apply(&v);
        match res {
            Ok(v) => Ok(v.to_string()),
            Err(e) => Ok(json!({ "ok": false, "error": e }).to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Book, Chapter};
    use std::path::Path;

    fn test_book() -> Book {
        Book {
            id: "b1".into(),
            title: "夜航船".into(),
            cover: Some("b1.jpg".into()),
            chapters: vec![
                Chapter {
                    title: "启航".into(),
                    file: "1.mp3".into(),
                },
                Chapter {
                    title: "风浪".into(),
                    file: "2.mp3".into(),
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn test_queue_for_book_builds_native_queue() {
        let base = Path::new("/tmp/poreader-test");
        let q = queue_for_book(base, &test_book());
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].title, "第1集 · 启航");
        assert_eq!(q[1].book_title, "夜航船");
        assert_eq!(q[1].chapter_index, 1);
        assert_eq!(q[1].chapter_count, 2);
        assert_eq!(q[1].path, "/tmp/poreader-test/books/b1/2.mp3");
        assert_eq!(
            q[1].cover_path.as_deref(),
            Some("/tmp/poreader-test/covers/b1.jpg")
        );
    }

    #[test]
    fn test_player_state_defaults_and_parse() {
        let raw = r#"{
            "status":"playing","bookId":"b1","index":1,"position":12.5,"duration":99.0,
            "speed":1.25,"finished":false,"title":"第2集 · 风浪","bookTitle":"夜航船",
            "chapterCount":2,"sleepMode":"minutes","sleepRemaining":321.0,
            "outputType":"bluetooth","outputName":"AirPods Pro","interrupted":false,
            "events":[{"type":"sleepTimerFired"}]
        }"#;
        let s: PlayerState = serde_json::from_str(raw).unwrap();
        assert!(s.has_queue());
        assert!(s.is_playing());
        assert_eq!(s.index, 1);
        assert_eq!(s.events[0].kind, "sleepTimerFired");
        assert!(s.output_type == "bluetooth");
        let idle: PlayerState = serde_json::from_str("{}").unwrap();
        assert!(!idle.has_queue());
        assert!(!idle.is_playing());
    }
}
