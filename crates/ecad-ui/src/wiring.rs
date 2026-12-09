//! Pantalla principal de taller: órdenes y lista de cableado (`/ordenes`, `/orden/:id`).

use leptos::prelude::*;
use leptos_router::components::A;
use leptos_router::hooks::use_params_map;
use serde::{Deserialize, Serialize};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiOrder {
    pub id: i64,
    pub revision_id: i64,
    pub espacio_instalacion: String,
    pub creada_en: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireRow {
    pub n: usize,
    pub clave: String,
    pub origen_estado: String,
    pub destino_estado: String,
    pub connection: serde_json::Value,
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderWiresResp {
    pub order: UiOrder,
    pub wires: Vec<WireRow>,
}

/// Estado agregado del cable a partir de sus dos extremos.
pub fn combined_state(orig: &str, dest: &str) -> &'static str {
    match (orig, dest) {
        ("comprobado", "comprobado") => "comprobado",
        ("hecho" | "comprobado", "hecho" | "comprobado") => "hecho",
        ("pendiente", "pendiente") => "pendiente",
        ("desmontar", _) | (_, "desmontar") => "desmontar",
        _ => "parcial",
    }
}

/// Color CSS orientativo para la muestra visual junto al código EPLAN.
pub fn color_swatch(code: &str) -> &'static str {
    match code.trim().to_ascii_uppercase().as_str() {
        "BK" | "SW" => "#111827",
        "BN" | "BR" => "#78350f",
        "RD" | "RT" => "#dc2626",
        "OG" | "OR" => "#ea580c",
        "YE" | "GE" => "#eab308",
        "GN" => "#16a34a",
        "BU" | "BL" => "#2563eb",
        "VT" | "VI" => "#7c3aed",
        "GY" | "GR" => "#6b7280",
        "WH" | "WS" => "#f8fafc",
        "PK" | "RS" => "#ec4899",
        "GNYE" | "GN/YE" => "#84cc16",
        _ => "#94a3b8",
    }
}

#[component]
pub fn OrdersView() -> impl IntoView {
    let orders = RwSignal::new(Vec::<UiOrder>::new());
    let err = RwSignal::new(Option::<String>::None);

    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        leptos::task::spawn_local(async move {
            match fetch_json::<Vec<UiOrder>>("/api/orders").await {
                Ok(list) => orders.set(list),
                Err(e) => err.set(Some(e)),
            }
        });
    });

    #[cfg(not(target_arch = "wasm32"))]
    let _ = (orders, err);

    view! {
        <section class="panel pad">
            <h2>"Órdenes de fabricación"</h2>
            {move || err.get().map(|e| view! { <p class="status">{e}</p> })}
            <ul class="list">
                {move || orders.get().into_iter().map(|o| {
                    let href = format!("/orden/{}", o.id);
                    let label = format!("Orden #{} — {} (Rev. {})", o.id, o.espacio_instalacion, o.revision_id);
                    view! {
                        <li class="rev-row">
                            <span>{label}</span>
                            <A href=href>"Abrir cableado"</A>
                        </li>
                    }
                }).collect_view()}
            </ul>
        </section>
    }
}

#[component]
pub fn WiringView() -> impl IntoView {
    let params = use_params_map();
    let order_id = move || params.read().get("id").and_then(|s| s.parse::<i64>().ok());

    let wires = RwSignal::new(Vec::<WireRow>::new());
    let order_label = RwSignal::new(String::from("Cargando orden…"));
    let query = RwSignal::new(String::new());
    let state_filter = RwSignal::new(String::from("todos"));
    let selected_key = RwSignal::new(Option::<String>::None);
    let csrf = RwSignal::new(Option::<String>::None);
    let undo_stack = RwSignal::new(Vec::<(String, String, String)>::new());
    let high_contrast = RwSignal::new(false);
    let status_msg = RwSignal::new(Option::<String>::None);
    let right_tab = RwSignal::new(String::from("ficha"));
    let plate_svg = RwSignal::new(Option::<String>::None);
    let wire_paths = RwSignal::new(std::collections::HashMap::<String, Vec<[f64; 2]>>::new());

    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        let Some(id) = order_id() else { return };
        leptos::task::spawn_local(async move {
            if let Ok(me) = fetch_json::<crate::office::MeResp>("/api/me").await {
                csrf.set(Some(me.csrf_token));
            }
            let url = format!("/api/orders/{id}/wires");
            match fetch_json::<OrderWiresResp>(&url).await {
                Ok(resp) => {
                    order_label.set(format!(
                        "Orden #{} · {}",
                        resp.order.id, resp.order.espacio_instalacion
                    ));
                    if let Some(first) = resp.wires.first() {
                        selected_key.set(Some(first.clave.clone()));
                    }
                    wires.set(resp.wires);
                }
                Err(e) => status_msg.set(Some(e)),
            }
            if let Ok(svg) = fetch_text(&format!("/api/orders/{id}/plate")).await {
                plate_svg.set(Some(svg));
            }
            if let Ok(paths) = fetch_json::<std::collections::HashMap<String, Vec<[f64; 2]>>>(
                &format!("/api/orders/{id}/wire-paths"),
            )
            .await
            {
                wire_paths.set(paths);
            }
        });

        // Suscripción SSE para reflejar cambios de otros operarios en vivo (< 1 s).
        let sse_url = format!("/api/orders/{id}/events/stream");
        if let Ok(es) = web_sys::EventSource::new(&sse_url) {
            let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
                move |ev: web_sys::MessageEvent| {
                    if let Some(text) = ev.data().as_string()
                        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
                        && let (Some(k), Some(ext), Some(est)) = (
                            val["conexion_clave"].as_str(),
                            val["extremo"].as_str(),
                            val["estado"].as_str(),
                        )
                    {
                        wires.update(|list| {
                            if let Some(w) = list.iter_mut().find(|w| w.clave == k) {
                                if ext == "destino" {
                                    w.destino_estado = est.to_owned();
                                } else {
                                    w.origen_estado = est.to_owned();
                                }
                            }
                        });
                    }
                },
            );
            let _ = es.add_event_listener_with_callback("wire", cb.as_ref().unchecked_ref());
            cb.forget();
        }
    });

    #[cfg(not(target_arch = "wasm32"))]
    let _ = (
        order_id,
        wires,
        order_label,
        csrf,
        undo_stack,
        status_msg,
        plate_svg,
        wire_paths,
    );

    let filtered = move || {
        let q = query.get().to_ascii_lowercase();
        let sf = state_filter.get();
        wires
            .get()
            .into_iter()
            .filter(|w| {
                let comb = combined_state(&w.origen_estado, &w.destino_estado);
                if sf != "todos" && comb != sf {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let src = w.connection["source"]["designation"]["full"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let dst = w.connection["target"]["designation"]["full"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let route = w.connection["route"]["value"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                            .to_ascii_lowercase()
                    })
                    .unwrap_or_default();
                src.contains(&q) || dst.contains(&q) || route.contains(&q)
            })
            .collect::<Vec<_>>()
    };

    let mark_end = move |clave: String, extremo: &'static str, nuevo: &'static str| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(id) = order_id() else { return };
            let Some(token) = csrf.get_untracked() else {
                status_msg.set(Some("Inicia sesión para marcar cables".into()));
                return;
            };
            leptos::task::spawn_local(async move {
                let url = format!("/api/orders/{id}/wires/state");
                let body = serde_json::json!({
                    "conexion_clave": clave,
                    "extremo": extremo,
                    "estado": nuevo,
                })
                .to_string();
                match post_json(&url, &token, &body).await {
                    Ok(resp) => {
                        let prev = resp["anterior"].as_str().unwrap_or("pendiente").to_owned();
                        undo_stack.update(|st| st.push((clave.clone(), extremo.to_owned(), prev)));
                        wires.update(|list| {
                            if let Some(w) = list.iter_mut().find(|w| w.clave == clave) {
                                if extremo == "destino" {
                                    w.destino_estado = nuevo.to_owned();
                                } else {
                                    w.origen_estado = nuevo.to_owned();
                                }
                            }
                        });
                    }
                    Err(e) => status_msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (
            clave, extremo, nuevo, order_id, csrf, undo_stack, status_msg,
        );
    };

    let undo_last = move |_| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some((clave, extremo, prev)) = undo_stack.try_update(|st| st.pop()).flatten()
            else {
                return;
            };
            let Some(id) = order_id() else { return };
            let Some(token) = csrf.get_untracked() else {
                return;
            };
            leptos::task::spawn_local(async move {
                let url = format!("/api/orders/{id}/wires/state");
                let body = serde_json::json!({
                    "conexion_clave": clave,
                    "extremo": extremo,
                    "estado": prev,
                })
                .to_string();
                if post_json(&url, &token, &body).await.is_ok() {
                    wires.update(|list| {
                        if let Some(w) = list.iter_mut().find(|w| w.clave == clave) {
                            if extremo == "destino" {
                                w.destino_estado = prev;
                            } else {
                                w.origen_estado = prev;
                            }
                        }
                    });
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (undo_stack, order_id, csrf);
    };

    let csv_href = move || {
        order_id()
            .map(|id| format!("/api/orders/{id}/wires/labels.csv"))
            .unwrap_or_default()
    };

    let take_offline = move |_| {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(id) = order_id() else { return };
            leptos::task::spawn_local(async move {
                match fetch_text(&format!("/api/orders/{id}/bundle")).await {
                    Ok(bundle) => {
                        if let Some(w) = web_sys::window()
                            && let Ok(Some(st)) = w.local_storage()
                        {
                            let _ = st.set_item(&format!("ecad_bundle_{id}"), &bundle);
                        }
                        status_msg.set(Some("Orden descargada para trabajar sin conexión".into()));
                    }
                    Err(e) => status_msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = (order_id, status_msg);
    };

    view! {
        <div class="wiring-shell" class:high-contrast=move || high_contrast.get()>
            <div class="wiring-toolbar">
                <strong>{move || order_label.get()}</strong>
                <input
                    type="search"
                    placeholder="Buscar (-XD11, borne, canaleta…)"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                />
                <select on:change=move |ev| state_filter.set(event_target_value(&ev))>
                    <option value="todos">"Todos"</option>
                    <option value="pendiente">"Pendientes"</option>
                    <option value="parcial">"Parciales"</option>
                    <option value="hecho">"Hechos"</option>
                    <option value="comprobado">"Comprobados"</option>
                </select>
                <button type="button" on:click=undo_last>"Deshacer"</button>
                <button type="button" on:click=move |_| high_contrast.update(|v| *v = !*v)>
                    "Alto contraste"
                </button>
                <button type="button" on:click=take_offline>"Llevar sin conexión"</button>
                <a class="btn-link" href=csv_href download="etiquetas.csv">"Etiquetas CSV"</a>
            </div>
            {move || status_msg.get().map(|s| view! { <p class="status">{s}</p> })}

            <div class="wiring-split">
                <div class="wiring-table-wrap">
                    <table class="wiring-table">
                        <thead>
                            <tr>
                                <th>"#"</th>
                                <th>"Origen"</th>
                                <th>"Destino"</th>
                                <th>"Sección"</th>
                                <th>"Color"</th>
                                <th>"Long."</th>
                                <th>"Estado"</th>
                            </tr>
                        </thead>
                        <tbody>
                            {move || filtered().into_iter().take(250).map(|w| {
                                let key = w.clave.clone();
                                let key_sel = key.clone();
                                let src = w.connection["source"]["designation"]["full"].as_str().unwrap_or("").to_owned();
                                let dst = w.connection["target"]["designation"]["full"].as_str().unwrap_or("").to_owned();
                                let sec = w.connection["cross_section"].as_str().unwrap_or("—").to_owned();
                                let col = w.connection["color"].as_str().unwrap_or("—").to_owned();
                                let len = w.connection["length"].as_str().unwrap_or("—").to_owned();
                                let comb = combined_state(&w.origen_estado, &w.destino_estado);
                                let swatch = color_swatch(&col);
                                view! {
                                    <tr
                                        class:selected=move || selected_key.get().as_deref() == Some(key_sel.as_str())
                                        on:click=move |_| selected_key.set(Some(key.clone()))
                                    >
                                        <td>{w.n}</td>
                                        <td class="mono">{src}</td>
                                        <td class="mono">{dst}</td>
                                        <td>{sec}</td>
                                        <td>
                                            <span class="swatch" style=format!("background:{swatch}")></span>
                                            {col}
                                        </td>
                                        <td>{len}</td>
                                        <td><span class=format!("badge badge-{comb}")>{comb}</span></td>
                                    </tr>
                                }
                            }).collect_view()}
                        </tbody>
                    </table>
                </div>

                <aside class="wire-card">
                    <div class="end-actions">
                        <button type="button" on:click=move |_| right_tab.set("ficha".into())>"Ficha"</button>
                        <button type="button" on:click=move |_| right_tab.set("placa".into())>"Placa"</button>
                    </div>
                    {move || {
                        if right_tab.get() == "placa" {
                            let svg = plate_svg.get().unwrap_or_else(|| "<p class=\"muted\">Sin vista de placa.</p>".into());
                            let overlay = selected_key.get().and_then(|k| {
                                let pts = wire_paths.get().get(&k).cloned()?;
                                if pts.len() < 2 {
                                    return None;
                                }
                                let poly = pts.iter().map(|[x, y]| format!("{x:.1},{y:.1}")).collect::<Vec<_>>().join(" ");
                                Some(format!("Recorrido ({} puntos): {poly}", pts.len()))
                            });
                            return view! {
                                <div class="plate-box">
                                    {overlay.map(|t| view! { <p class="mono muted">{t}</p> })}
                                    <div class="plate-svg" inner_html=svg></div>
                                </div>
                            }.into_any();
                        }
                        let sel = selected_key.get();
                        let current = sel.and_then(|k| wires.get().into_iter().find(|w| w.clave == k));
                        match current {
                            None => view! { <p class="muted">"Selecciona un cable."</p> }.into_any(),
                            Some(w) => {
                                let src = w.connection["source"]["designation"]["full"].as_str().unwrap_or("").to_owned();
                                let dst = w.connection["target"]["designation"]["full"].as_str().unwrap_or("").to_owned();
                                let src_tr = w.connection["source"]["treatment"].as_str().unwrap_or("—").to_owned();
                                let dst_tr = w.connection["target"]["treatment"].as_str().unwrap_or("—").to_owned();
                                let pot = w.connection["potential"].as_str().unwrap_or("—").to_owned();
                                let typ = w.connection["conductor_type"].as_str().unwrap_or("—").to_owned();
                                let k1 = w.clave.clone();
                                let k2 = w.clave.clone();
                                let k3 = w.clave.clone();
                                let k4 = w.clave.clone();
                                view! {
                                    <h3>{format!("Cable #{}", w.n)}</h3>
                                    <p class="mono">{format!("{src}  →  {dst}")}</p>
                                    <dl class="kv">
                                        <dt>"Potencial"</dt><dd>{pot}</dd>
                                        <dt>"Conductor"</dt><dd>{typ}</dd>
                                        <dt>"Trat. origen"</dt><dd>{src_tr}</dd>
                                        <dt>"Trat. destino"</dt><dd>{dst_tr}</dd>
                                    </dl>
                                    <div class="end-actions">
                                        <p>{format!("Origen: {}", w.origen_estado)}</p>
                                        <button type="button" on:click=move |_| mark_end(k1.clone(), "origen", "hecho")>"Origen hecho"</button>
                                        <button type="button" on:click=move |_| mark_end(k2.clone(), "origen", "comprobado")>"Comprobado"</button>
                                    </div>
                                    <div class="end-actions">
                                        <p>{format!("Destino: {}", w.destino_estado)}</p>
                                        <button type="button" on:click=move |_| mark_end(k3.clone(), "destino", "hecho")>"Destino hecho"</button>
                                        <button type="button" on:click=move |_| mark_end(k4.clone(), "destino", "comprobado")>"Comprobado"</button>
                                    </div>
                                }.into_any()
                            }
                        }
                    }}
                </aside>
            </div>
        </div>
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn fetch_text(url: &str) -> Result<String, String> {
    let window = web_sys::window().ok_or("sin window")?;
    let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url))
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
    Ok(text)
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn fetch_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let window = web_sys::window().ok_or("sin window")?;
    let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url))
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
pub(crate) async fn post_json(
    url: &str,
    csrf: &str,
    body: &str,
) -> Result<serde_json::Value, String> {
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    let headers = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    headers
        .set("Content-Type", "application/json")
        .map_err(|e| format!("{e:?}"))?;
    headers
        .set("X-CSRF-Token", csrf)
        .map_err(|e| format!("{e:?}"))?;
    init.set_headers(&headers);
    init.set_body(&wasm_bindgen::JsValue::from_str(body));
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
