//! Pantalla de oficina (login, proyectos, subida de `.epdz` y publicación).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiUser {
    pub id: i64,
    pub nombre: String,
    pub rol: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeResp {
    pub user: UiUser,
    pub csrf_token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiProject {
    pub id: i64,
    pub numero: String,
    pub nombre: String,
    pub cliente: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiRevision {
    pub id: i64,
    pub proyecto_id: i64,
    pub n: i64,
    pub estado: String,
    pub notas: String,
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiJob {
    pub id: i64,
    pub estado: String,
    pub progreso: i64,
    pub error: Option<String>,
    pub revision_id: Option<i64>,
}

#[component]
pub fn LoginView() -> impl IntoView {
    let user = RwSignal::new(String::new());
    let pass = RwSignal::new(String::new());
    let status = RwSignal::new(Option::<String>::None);

    let on_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        #[cfg(target_arch = "wasm32")]
        {
            let nombre = user.get_untracked();
            let clave = pass.get_untracked();
            leptos::task::spawn_local(async move {
                let body = serde_json::json!({ "nombre": nombre, "clave": clave }).to_string();
                match api_json::<MeResp>("POST", "/api/login", None, Some(&body)).await {
                    Ok(me) => {
                        status.set(Some(format!(
                            "Sesión iniciada como {} ({})",
                            me.user.nombre, me.user.rol
                        )));
                    }
                    Err(e) => status.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (user, pass, status);
    };

    view! {
        <section class="panel pad">
            <h2>"Acceso al taller y oficina"</h2>
            <form class="stack" on:submit=on_submit>
                <label class="field">
                    <span>"Usuario"</span>
                    <input
                        type="text"
                        required
                        prop:value=move || user.get()
                        on:input=move |ev| user.set(event_target_value(&ev))
                    />
                </label>
                <label class="field">
                    <span>"Contraseña"</span>
                    <input
                        type="password"
                        required
                        prop:value=move || pass.get()
                        on:input=move |ev| pass.set(event_target_value(&ev))
                    />
                </label>
                <button type="submit" class="primary">"Entrar"</button>
            </form>
            {move || status.get().map(|s| view! { <p class="status">{s}</p> })}
        </section>
    }
}

#[component]
pub fn OfficeView() -> impl IntoView {
    let me = RwSignal::new(Option::<MeResp>::None);
    let projects = RwSignal::new(Vec::<UiProject>::new());
    let selected_id = RwSignal::new(Option::<i64>::None);
    let revisions = RwSignal::new(Vec::<UiRevision>::new());
    let new_num = RwSignal::new(String::new());
    let new_name = RwSignal::new(String::new());
    let new_client = RwSignal::new(String::new());
    let msg = RwSignal::new(Option::<String>::None);
    let file_ref = NodeRef::<leptos::html::Input>::new();

    #[cfg(target_arch = "wasm32")]
    {
        Effect::new(move |_| {
            leptos::task::spawn_local(async move {
                if let Ok(m) = api_json::<MeResp>("GET", "/api/me", None, None).await {
                    me.set(Some(m));
                    if let Ok(list) =
                        api_json::<Vec<UiProject>>("GET", "/api/projects", None, None).await
                    {
                        if let Some(first) = list.first() {
                            selected_id.set(Some(first.id));
                        }
                        projects.set(list);
                    }
                }
            });
        });

        Effect::new(move |_| {
            if let Some(pid) = selected_id.get() {
                leptos::task::spawn_local(async move {
                    let url = format!("/api/projects/{pid}/revisions");
                    if let Ok(revs) = api_json::<Vec<UiRevision>>("GET", &url, None, None).await {
                        revisions.set(revs);
                    }
                });
            }
        });
    }

    let create_project = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        #[cfg(target_arch = "wasm32")]
        {
            let Some(m) = me.get_untracked() else {
                msg.set(Some("Inicia sesión primero en /login".into()));
                return;
            };
            let body = serde_json::json!({
                "numero": new_num.get_untracked(),
                "nombre": new_name.get_untracked(),
                "cliente": new_client.get_untracked(),
            })
            .to_string();
            leptos::task::spawn_local(async move {
                match api_json::<UiProject>(
                    "POST",
                    "/api/projects",
                    Some(&m.csrf_token),
                    Some(&body),
                )
                .await
                {
                    Ok(p) => {
                        selected_id.set(Some(p.id));
                        projects.update(|list| list.insert(0, p));
                        new_num.set(String::new());
                        new_name.set(String::new());
                        new_client.set(String::new());
                        msg.set(Some("Proyecto creado".into()));
                    }
                    Err(e) => msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (
            me,
            projects,
            selected_id,
            new_num,
            new_name,
            new_client,
            msg,
        );
    };

    let upload_epdz = move |_| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(m) = me.get_untracked() else {
                msg.set(Some("Inicia sesión primero".into()));
                return;
            };
            let Some(pid) = selected_id.get_untracked() else {
                msg.set(Some("Selecciona un proyecto".into()));
                return;
            };
            let Some(input) = file_ref.get_untracked() else {
                return;
            };
            let el: web_sys::HtmlInputElement = input.into();
            let Some(files) = el.files() else { return };
            let Some(file) = files.get(0) else {
                msg.set(Some("Elige un archivo .epdz".into()));
                return;
            };
            leptos::task::spawn_local(async move {
                match upload_file(pid, &m.csrf_token, &file).await {
                    Ok(job) => {
                        msg.set(Some(format!(
                            "Subida en cola (trabajo #{}, {}%)",
                            job.id, job.progreso
                        )));
                        let url = format!("/api/projects/{pid}/revisions");
                        if let Ok(revs) = api_json::<Vec<UiRevision>>("GET", &url, None, None).await
                        {
                            revisions.set(revs);
                        }
                    }
                    Err(e) => msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (file_ref, me, selected_id, revisions, msg);
    };

    let publish = move |rev_id: i64| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(m) = me.get_untracked() else { return };
            leptos::task::spawn_local(async move {
                let url = format!("/api/revisions/{rev_id}/publish");
                match api_json::<UiRevision>("POST", &url, Some(&m.csrf_token), None).await {
                    Ok(updated) => {
                        revisions.update(|list| {
                            if let Some(r) = list.iter_mut().find(|r| r.id == updated.id) {
                                *r = updated;
                            }
                        });
                        msg.set(Some(format!("Revisión #{rev_id} publicada")));
                    }
                    Err(e) => msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (rev_id, me, revisions, msg);
    };

    view! {
        <section class="panel pad">
            <h2>"Oficina técnica: proyectos y revisiones"</h2>
            {move || match me.get() {
                None => view! {
                    <p class="muted">"Inicia sesión en "<a href="/login">"/login"</a>" para gestionar proyectos."</p>
                }.into_any(),
                Some(m) => view! {
                    <p class="muted">{format!("Conectado: {} ({})", m.user.nombre, m.user.rol)}</p>
                }.into_any(),
            }}
            {move || msg.get().map(|s| view! { <p class="status">{s}</p> })}

            <form class="row-form" on:submit=create_project>
                <input type="text" placeholder="Número" prop:value=move || new_num.get() on:input=move |ev| new_num.set(event_target_value(&ev)) />
                <input type="text" placeholder="Nombre del proyecto" required prop:value=move || new_name.get() on:input=move |ev| new_name.set(event_target_value(&ev)) />
                <input type="text" placeholder="Cliente" prop:value=move || new_client.get() on:input=move |ev| new_client.set(event_target_value(&ev)) />
                <button type="submit">"Nuevo proyecto"</button>
            </form>

            <div class="office-grid">
                <div>
                    <h3>"Proyectos"</h3>
                    <ul class="list">
                        {move || projects.get().into_iter().map(|p| {
                            let id = p.id;
                            view! {
                                <li>
                                    <button
                                        type="button"
                                        class:active=move || selected_id.get() == Some(id)
                                        on:click=move |_| selected_id.set(Some(id))
                                    >
                                        {format!("{} — {}", p.numero, p.nombre)}
                                    </button>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </div>
                <div>
                    <h3>"Revisiones"</h3>
                    <div class="row-form">
                        <input type="file" accept=".epdz" node_ref=file_ref />
                        <button type="button" on:click=upload_epdz>"Subir .epdz"</button>
                    </div>
                    <ul class="list">
                        {move || revisions.get().into_iter().map(|r| {
                            let id = r.id;
                            let is_draft = r.estado == "borrador";
                            view! {
                                <li class="rev-row">
                                    <span>{format!("Rev. {} ({})", r.n, r.estado)}</span>
                                    {is_draft.then(|| view! {
                                        <button type="button" on:click=move |_| publish(id)>"Publicar"</button>
                                    })}
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </div>
            </div>
        </section>
    }
}

#[cfg(target_arch = "wasm32")]
async fn api_json<T: serde::de::DeserializeOwned>(
    method: &str,
    url: &str,
    csrf: Option<&str>,
    body: Option<&str>,
) -> Result<T, String> {
    let init = web_sys::RequestInit::new();
    init.set_method(method);
    let headers = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    if let Some(c) = csrf {
        headers
            .set("X-CSRF-Token", c)
            .map_err(|e| format!("{e:?}"))?;
    }
    if let Some(b) = body {
        headers
            .set("Content-Type", "application/json")
            .map_err(|e| format!("{e:?}"))?;
        init.set_body(&wasm_bindgen::JsValue::from_str(b));
    }
    init.set_headers(&headers);
    let req = web_sys::Request::new_with_str_and_init(url, &init).map_err(|e| format!("{e:?}"))?;
    let window = web_sys::window().ok_or("sin window")?;
    let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&req))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let resp: web_sys::Response = resp_val.dyn_into().map_err(|e| format!("{e:?}"))?;
    let text_val = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("{e:?}"))?;
    let text = text_val.as_string().unwrap_or_default();
    if !resp.ok() {
        return Err(if text.is_empty() {
            format!("HTTP {}", resp.status())
        } else {
            text
        });
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
async fn upload_file(project_id: i64, csrf: &str, file: &web_sys::File) -> Result<UiJob, String> {
    let form = web_sys::FormData::new().map_err(|e| format!("{e:?}"))?;
    form.append_with_blob("file", file)
        .map_err(|e| format!("{e:?}"))?;
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    let headers = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    headers
        .set("X-CSRF-Token", csrf)
        .map_err(|e| format!("{e:?}"))?;
    init.set_headers(&headers);
    init.set_body(&form);
    let url = format!("/api/projects/{project_id}/revisions");
    let req = web_sys::Request::new_with_str_and_init(&url, &init).map_err(|e| format!("{e:?}"))?;
    let window = web_sys::window().ok_or("sin window")?;
    let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&req))
        .await
        .map_err(|e| format!("{e:?}"))?;
    let resp: web_sys::Response = resp_val.dyn_into().map_err(|e| format!("{e:?}"))?;
    let text_val = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("{e:?}"))?;
    let text = text_val.as_string().unwrap_or_default();
    if !resp.ok() {
        return Err(if text.is_empty() {
            format!("HTTP {}", resp.status())
        } else {
            text
        });
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}
