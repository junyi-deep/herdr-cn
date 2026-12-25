//! Explicit screenshot pastes in one team tab. Only this scope's unsubmitted
//! generated paths may be unlinked, never the user's selected files.
use super::{HostError, HostResult, Instance, TEAM_MOD, SNAPSHOT, Value, json, to_host};
use std::{
    cell::RefCell,
    collections::HashSet,
    fs,
    io::{Cursor, Write},
    path::Path,
};
const LIMIT: usize = 10 * 1024 * 1024;
const INVALID: &str = "请选择不超过 10 MB 的图片 / Paste an image up to 10 MB";
const SAVE: &str = "无法保存截图 / Could not save screenshot";

pub(super) struct Draft {
    origin: Option<Value>,
    images: RefCell<HashSet<String>>,
}
impl Draft {
    pub fn new(inst: &Instance) -> Self {
        let p = &inst.props;
        Self {
            origin: (inst.name == TEAM_MOD && p["page"] == "team" && p["overlay"].is_null())
                .then(|| json!({"space":p["space"],"project":p["project"],"id":p["team"]})),
            images: RefCell::default(),
        }
    }
    pub fn active(&self, req: &Value) -> bool {
        if !matches!(
            req["op"].as_str(),
            Some("team_paste_image" | "team_discard_image" | "team_chat")
        ) {
            return false;
        }
        self.origin.as_ref().is_some_and(|origin| {
            SNAPSHOT.with_borrow(|s| {
                s.cn.views.as_array().is_some_and(|list| {
                    list.iter().any(|v| {
                        v["active"] == true
                            && v["page"] == "team"
                            && v["terminal"].is_null()
                            && ["id", "space", "project"].iter().all(|&key| {
                                req[key].as_str().is_some_and(|s| !s.is_empty())
                                    && req[key] == origin[key]
                                    && v[key] == origin[key]
                            })
                    })
                })
            })
        })
    }
    pub fn paste(&self) -> HostResult {
        let bytes = herdr_shell::with_current_app(|cx| {
            cx.read_from_clipboard()?
                .entries()
                .iter()
                .find_map(|entry| match entry {
                    gpui::ClipboardEntry::Image(i) if i.bytes.len() <= LIMIT => {
                        Some(i.bytes.clone())
                    }
                    _ => None,
                })
        })
        .flatten()
        .ok_or_else(|| HostError::new(INVALID))?;
        let dir = crate::mods::app_dir().join("mission").join("attachments");
        let path = self.save(&dir, &bytes).map_err(HostError::new)?;
        Ok(to_host(&json!({"path":path})))
    }
    fn save(&self, dir: &Path, bytes: &[u8]) -> Result<String, &'static str> {
        if bytes.len() > LIMIT || self.images.borrow().len() >= 8 {
            return Err(INVALID);
        }
        let mut png = Cursor::new(Vec::new());
        let (bytes, ext) = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            (bytes, "png")
        } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            (bytes, "jpg")
        } else {
            let mut reader = image::ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|_| INVALID)?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(128 * 1024 * 1024);
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            reader.limits(limits);
            let img = reader.decode().map_err(|_| INVALID)?;
            img.write_to(&mut png, image::ImageFormat::Png)
                .map_err(|_| INVALID)?;
            if png.get_ref().len() > LIMIT {
                return Err(INVALID);
            }
            (png.get_ref().as_slice(), "png")
        };
        fs::create_dir_all(dir).map_err(|_| SAVE)?;
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err(SAVE);
        }
        let name = dir.join(format!("screenshot-{}.{}", uuid::Uuid::new_v4(), ext));
        let path = name.to_str().ok_or(SAVE)?.to_owned();
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&name).map_err(|_| SAVE)?;
        if file.write_all(bytes).is_err() {
            drop(file);
            let _ = fs::remove_file(name);
            return Err(SAVE);
        }
        self.images.borrow_mut().insert(path.clone());
        Ok(path)
    }
    pub fn discard(&self, path: &str) {
        if self.images.borrow_mut().remove(path) {
            let _ = fs::remove_file(path);
        }
    }
    pub fn commit(&self, files: &Value) {
        for path in files
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.images.borrow_mut().remove(path);
        }
    }
}
impl Drop for Draft {
    fn drop(&mut self) {
        for path in self.images.get_mut().drain() {
            let _ = fs::remove_file(path);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn team() -> Instance {
        Instance {
            name: TEAM_MOD.into(),
            props: json!({"page":"team","space":"s","project":"p","team":"m"}),
        }
    }
    #[test]
    fn composer_bound_to_active_feed() {
        let mut req =
            json!({"op":"team_chat","space":"s","project":"p","id":"m","native_command":"/status"});
        let d = Draft::new(&team());
        let saved = SNAPSHOT.with_borrow_mut(|s| {
            std::mem::replace(
                &mut s.cn.views,
                json!([{"active":true,"page":"team","space":"s","project":"p","id":"m"}]),
            )
        });
        assert!(d.active(&req));
        assert!(
            !Draft::new(&Instance {
                name: "sheet-side".into(),
                ..team()
            })
            .active(&req)
        );
        req["id"] = json!("other");
        assert!(!d.active(&req));
        req["id"] = json!("m");
        SNAPSHOT.with_borrow_mut(|s| s.cn.views[0]["terminal"] = json!("t1"));
        assert!(!d.active(&req));
        SNAPSHOT.with_borrow_mut(|s| s.cn.views = saved);
    }
    #[test]
    fn composer_only_removes_own_unsubmitted_images() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let d = Draft::new(&team());
        let mut bytes = Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut bytes, image::ImageFormat::Bmp)
            .unwrap();
        assert!(d.save(&dir, b"not an image").is_err());
        let create = || d.save(&dir, bytes.get_ref()).unwrap();
        let (a, b, c) = (create(), create(), create());
        let file = dir.join("user-file");
        fs::write(&file, b"user").unwrap();
        d.discard(file.to_str().unwrap());
        d.discard(&a);
        d.commit(&json!([b]));
        drop(d);
        assert!(file.exists() && !Path::new(&a).exists() && !Path::new(&c).exists());
        assert!(fs::read(&b).unwrap().starts_with(b"\x89PNG"));
        fs::remove_dir_all(dir).unwrap();
    }
}
