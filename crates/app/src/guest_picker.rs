//! A saved organisation is a local alias and tenant UUID, never the invitation URL.
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{Dialog, DialogFooter};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use store::account::{Account, guest_profile};
use crate::theme;

static LABEL: Mutex<Option<String>> = Mutex::new(None);
const PAGE: usize = 3;

fn directory() -> io::Result<PathBuf> {
    Account::default().data_local_dir()
        .map(|p| p.join("guest-organisations"))
        .ok_or_else(|| io::Error::other("No local account folder"))
}

fn write(dir: &Path, name: &str, value: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(value.as_bytes())?;
    tmp.persist(dir.join(name)).map_err(|e| e.error)?;
    Ok(())
}

fn tenant(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let id = if let Ok(url) = url::Url::parse(raw) {
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some()
            || url.port().is_some()
            || !matches!(url.host_str(), Some("teams.microsoft.com" | "teams.cloud.microsoft"))
        { return None; }
        let mut ids = url.query_pairs().filter(|(key,_)| key.eq_ignore_ascii_case("tenantId"));
        let value = ids.next()?.1.into_owned();
        if ids.next().is_some() { return None; }
        value
    } else {
        raw.to_owned()
    };
    guest_profile(&id).ok()?;
    if id.eq_ignore_ascii_case(session::CONSUMER_TENANT_ID) || id == "00000000-0000-0000-0000-000000000000" {
        return None;
    }
    Some(id.to_ascii_lowercase())
}

fn restored(dir: &Path) -> Option<String> {
    let id = fs::read_to_string(dir.join("last")).ok()?;
    if tenant(&id).as_deref() != Some(id.as_str()) || !dir.join(&id).is_file() {
        return None;
    }
    guest_profile(&id).ok()
}

pub fn resume() -> Option<String> {
    restored(&directory().ok()?)
}

fn alias(dir: &Path, id: &str) -> String {
    fs::read_to_string(dir.join(id)).ok()
        .filter(|name| valid_name(name))
        .unwrap_or_else(|| format!("Guest · {}", &id[..8]))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 32 && !name.chars().any(char::is_control)
}

pub fn remember(account: &Account) -> io::Result<()> {
    let dir = directory()?;
    if let Some(id) = account.guest_tenant() {
        let name = alias(&dir, id);
        if !dir.join(id).exists() { write(&dir, id, &name)?; }
        *LABEL.lock().unwrap() = Some(name);
        write(&dir, "last", id)?;
    } else if account.name().is_none() && dir.exists() {
        write(&dir, "last", "")?;
    }
    Ok(())
}

pub fn badge(account: &Account) -> SharedString {
    if account.guest_tenant().is_some() {
        let guard = LABEL.lock().unwrap();
        let name = guard.as_deref().unwrap_or("Organisation");
        let mut short: String = name.chars().take(20).collect();
        if short != name { short.push('…'); }
        format!("{short} (Guest) ▾").into()
    } else {
        format!("{} ▾", account.name().unwrap_or("Accounts")).into()
    }
}

fn launch(id: Option<&str>) -> io::Result<()> {
    let dir = directory()?;
    if store::account::process().guest_tenant() != id || (id.is_none() && store::account::process().name().is_some()) {
        let mut cmd = std::process::Command::new(std::env::current_exe()?);
        cmd.env_remove(app_base::updater::RELAUNCH_ENV);
        if let Some(id) = id {
            cmd.args(["--tenant-id", id]);
        } else {
            cmd.arg("--default-profile");
        }
        let mut child = cmd.spawn()?;
        std::thread::spawn(move || { let _ = child.wait(); });
    }
    write(&dir, "last", id.unwrap_or(""))
}

struct Picker {
    name: Entity<InputState>,
    link: Entity<InputState>,
    saved: Vec<(String,String)>,
    page: usize,
    error: Option<String>,
}

impl Picker {
    fn finish(&mut self, result: io::Result<()>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(()) => window.close_dialog(cx),
            Err(e) => {
                self.error = Some(format!("Could not open the account. {e}"));
                cx.notify();
            }
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let raw = self.link.read(cx).value().trim().to_owned();
        let current = store::account::process().guest_tenant();
        let id = if raw.is_empty() { current.map(str::to_owned) } else { tenant(&raw) };
        let Some(id) = id else {
            self.error = Some("Paste a Teams link containing tenantId or a tenant UUID.".into());
            cx.notify();
            return;
        };
        if !valid_name(&name) {
            self.error = Some("Enter a local name of 1 to 32 characters.".into());
            cx.notify();
            return;
        }
        let result = directory().and_then(|dir| write(&dir, &id, &name)).and_then(|_| {
            if current == Some(id.as_str()) {
                *LABEL.lock().unwrap() = Some(name);
                cx.refresh_windows();
            }
            launch(Some(&id))
        });
        self.finish(result, window, cx);
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().gap(px(6.)).child(
            Button::new("default-profile").label("Open main account").on_click(
                _cx.listener(|this, _, window, cx| this.finish(launch(None), window, cx))
            )
        );
        for (index, (id, name)) in self.saved.iter().enumerate().skip(self.page * PAGE).take(PAGE) {
            let id = id.clone();
            let marker = if store::account::process().guest_tenant() == Some(id.as_str()) { "Current · " } else { "" };
            list = list.child(Button::new(("saved-guest", index)).label(format!("{marker}{name} · {}", &id[..8]))
                .on_click(_cx.listener(move |this, _, window, cx| {
                    this.finish(launch(Some(&id)), window, cx);
                })));
        }
        if self.saved.len() > PAGE {
            list = list.child(h_flex().gap(px(8.))
                .child(Button::new("guest-prev").label("Previous").on_click(_cx.listener(|this, _, _, cx| {
                    this.page = this.page.saturating_sub(1);
                    cx.notify();
                })))
                .child(Button::new("guest-next").label("Next").on_click(_cx.listener(|this, _, _, cx| {
                    if (this.page + 1) * PAGE < this.saved.len() { this.page += 1; }
                    cx.notify();
                }))));
        }
        let help = if store::account::process().guest_tenant().is_some() {
            "Leave the link blank to rename this guest account."
        } else {
            "Only the name and tenant ID are saved on this Mac."
        };
        v_flex().gap(px(10.))
            .child(list)
            .child(div().mt(px(6.)).font_weight(FontWeight::SEMIBOLD).child("Add guest organisation"))
            .child(Input::new(&self.name))
            .child(Input::new(&self.link))
            .child(div().text_size(px(12.)).text_color(theme::text_muted()).child(help))
            .when_some(self.error.clone(), |form, error| {
                form.child(div().text_size(px(12.)).text_color(theme::red_soft()).child(error))
            })
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    let mut saved = Vec::new();
    if let Ok(dir) = directory() && let Ok(files) = fs::read_dir(&dir) {
        for file in files.flatten() {
            let id = file.file_name().to_string_lossy().into_owned();
            if tenant(&id).as_deref() == Some(id.as_str()) {
                saved.push((id.clone(), alias(&dir, &id)));
            }
        }
    }
    saved.sort_by_key(|(_, name)| name.to_lowercase());
    let name = cx.new(|cx| InputState::new(window, cx).placeholder("Organisation name"));
    let link = cx.new(|cx| InputState::new(window, cx).placeholder("Teams link or tenant ID"));
    let form = cx.new(|_| Picker { name: name.clone(), link, saved, page: 0, error: None });
    window.open_dialog(cx, move |dialog: Dialog, _, _| {
        let submit = form.clone();
        let footer = DialogFooter::new()
            .child(Button::new("cancel-guest").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
            .child(Button::new("save-guest").primary().label("Save and open").on_click(move |_, window, cx| {
                submit.update(cx, |this, cx| this.submit(window, cx));
            }));
        dialog.title("Accounts and organisations").w(px(440.)).child(form.clone()).footer(footer)
    });
    window.defer(cx, move |window, cx| name.update(cx, |input, cx| input.focus(window, cx)));
}

#[cfg(test)]
mod tests {
    use super::{alias, restored, tenant, valid_name, write};
    const ID: &str = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";

    #[test]
    fn guest_profile_links() {
        for host in ["teams.microsoft.com", "teams.cloud.microsoft"] {
            let link = format!("https://{host}/l/channel/x?groupId=abc&tenantId={ID}&login_hint=ignore");
            assert_eq!(tenant(&link).as_deref(), Some(ID));
        }
        assert_eq!(tenant(&ID.to_uppercase()).as_deref(), Some(ID));
        for bad in [
            format!("https://teams.microsoft.com.invalid/?tenantId={ID}"),
            format!("https://teams.microsoft.com/?tenantId={ID}&tenantId={ID}"),
            format!("http://teams.microsoft.com/?tenantId={ID}"),
            format!("https://teams.microsoft.com/?groupId={ID}"),
            "../other".into(),
        ] { assert_eq!(tenant(&bad), None); }
    }

    #[test]
    fn guest_profile_cold_restart() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        write(dir, "last", ID).unwrap();
        assert_eq!(restored(dir), None);
        write(dir, ID, "Example Club").unwrap();
        assert_eq!(restored(dir), Some(format!("g-{ID}")));
        assert_eq!(alias(dir, ID), "Example Club");
        write(dir, "last", "").unwrap();
        assert_eq!(restored(dir), None);
        assert!(!valid_name("  "));
        assert!(!valid_name(&"x".repeat(33)));
    }
}
