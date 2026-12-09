//! Pantalla de montaje, picking de material, cortes, mecanizado y descarga STL.

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BomRow {
    pub part_number: String,
    pub manufacturer: Option<String>,
    pub description: Option<String>,
    pub gtin: Option<String>,
    pub datasheet: Option<String>,
    pub quantity: usize,
    #[serde(default)]
    pub estado: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountingRow {
    pub designation: String,
    pub plate: String,
    pub role: Option<String>,
    pub part_number: Option<String>,
    pub x: f64,
    pub y: f64,
    #[serde(default)]
    pub estado: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutRow {
    pub designation: String,
    pub plate: Option<String>,
    pub role: String,
    pub part_number: Option<String>,
    pub length: Option<f64>,
}

#[component]
pub fn MontajeView() -> impl IntoView {
    let params = use_params_map();
    let order_id = move || params.read().get("id").and_then(|s| s.parse::<i64>().ok());

    let tab = RwSignal::new(String::from("bom"));
    let bom = RwSignal::new(Vec::<BomRow>::new());
    let mounting = RwSignal::new(Vec::<MountingRow>::new());
    let cuts = RwSignal::new(Vec::<CutRow>::new());
    let drill_svg = RwSignal::new(String::new());
    let gtin_input = RwSignal::new(String::new());
    let csrf = RwSignal::new(Option::<String>::None);
    let msg = RwSignal::new(Option::<String>::None);

    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        let Some(id) = order_id() else { return };
        leptos::task::spawn_local(async move {
            if let Ok(me) = crate::wiring::fetch_json::<crate::office::MeResp>("/api/me").await {
                csrf.set(Some(me.csrf_token));
            }
            if let Ok(b) =
                crate::wiring::fetch_json::<Vec<BomRow>>(&format!("/api/orders/{id}/bom")).await
            {
                bom.set(b);
            }
            if let Ok(m) =
                crate::wiring::fetch_json::<Vec<MountingRow>>(&format!("/api/orders/{id}/mounting"))
                    .await
            {
                mounting.set(m);
            }
            if let Ok(c) =
                crate::wiring::fetch_json::<Vec<CutRow>>(&format!("/api/orders/{id}/cuts")).await
            {
                cuts.set(c);
            }
            if let Ok(svg) =
                crate::wiring::fetch_text(&format!("/api/orders/{id}/drilling/all")).await
            {
                drill_svg.set(svg);
            }
        });
    });

    #[cfg(not(target_arch = "wasm32"))]
    let _ = (order_id, bom, mounting, cuts, drill_svg, csrf, msg);

    let scan_gtin = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        #[cfg(target_arch = "wasm32")]
        {
            let Some(id) = order_id() else { return };
            let Some(token) = csrf.get_untracked() else {
                msg.set(Some("Inicia sesión para marcar material".into()));
                return;
            };
            let code = gtin_input.get_untracked().trim().to_owned();
            if code.is_empty() {
                return;
            }
            leptos::task::spawn_local(async move {
                let body = serde_json::json!({ "gtin": code, "estado": "hecho" }).to_string();
                match crate::wiring::post_json(
                    &format!("/api/orders/{id}/parts/state"),
                    &token,
                    &body,
                )
                .await
                {
                    Ok(row) => {
                        let key = row["pieza_clave"].as_str().unwrap_or("").to_owned();
                        bom.update(|list| {
                            if let Some(b) = list.iter_mut().find(|x| x.part_number == key) {
                                b.estado = "hecho".into();
                            }
                        });
                        gtin_input.set(String::new());
                        msg.set(Some(format!("Material recogido: {key}")));
                    }
                    Err(e) => msg.set(Some(e)),
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = gtin_input;
    };

    let stl_href = move || {
        order_id()
            .map(|id| format!("/api/orders/{id}/stl"))
            .unwrap_or_default()
    };
    let labels_href = move || {
        order_id()
            .map(|id| format!("/api/orders/{id}/parts/labels.csv"))
            .unwrap_or_default()
    };

    view! {
        <div class="wiring-shell">
            <div class="wiring-toolbar">
                <strong>"Montaje y material"</strong>
                <button type="button" on:click=move |_| tab.set("bom".into())>"Material (Picking)"</button>
                <button type="button" on:click=move |_| tab.set("mounting".into())>"Lista de montaje"</button>
                <button type="button" on:click=move |_| tab.set("cuts".into())>"Cortes"</button>
                <button type="button" on:click=move |_| tab.set("drilling".into())>"Mecanizado"</button>
                <a class="btn-link" href=stl_href>"Descargar STL"</a>
                <a class="btn-link" href=labels_href download="etiquetas-piezas.csv">"Etiquetas piezas CSV"</a>
            </div>
            {move || msg.get().map(|s| view! { <p class="status">{s}</p> })}

            {move || match tab.get().as_str() {
                "bom" => view! {
                    <div>
                        <form class="row-form" on:submit=scan_gtin>
                            <input
                                type="text"
                                placeholder="Escanear GTIN con lector USB…"
                                prop:value=move || gtin_input.get()
                                on:input=move |ev| gtin_input.set(event_target_value(&ev))
                            />
                            <button type="submit">"Marcar recogido"</button>
                        </form>
                        <div class="wiring-table-wrap">
                            <table class="wiring-table">
                                <thead>
                                    <tr><th>"Referencia"</th><th>"Fabricante"</th><th>"Descripción"</th><th>"Cant."</th><th>"GTIN"</th><th>"Estado"</th></tr>
                                </thead>
                                <tbody>
                                    {move || bom.get().into_iter().map(|b| view! {
                                        <tr>
                                            <td class="mono">{b.part_number}</td>
                                            <td>{b.manufacturer.unwrap_or_else(|| "—".into())}</td>
                                            <td>{b.description.unwrap_or_else(|| "—".into())}</td>
                                            <td>{b.quantity}</td>
                                            <td class="mono">{b.gtin.unwrap_or_else(|| "—".into())}</td>
                                            <td>{b.estado}</td>
                                        </tr>
                                    }).collect_view()}
                                </tbody>
                            </table>
                        </div>
                    </div>
                }.into_any(),
                "mounting" => view! {
                    <div class="wiring-table-wrap">
                        <table class="wiring-table">
                            <thead>
                                <tr><th>"Placa"</th><th>"Designación"</th><th>"Rol"</th><th>"Artículo"</th><th>"X / Y (mm)"</th></tr>
                            </thead>
                            <tbody>
                                {move || mounting.get().into_iter().take(300).map(|m| view! {
                                    <tr>
                                        <td>{m.plate}</td>
                                        <td class="mono">{m.designation}</td>
                                        <td>{m.role.unwrap_or_else(|| "—".into())}</td>
                                        <td class="mono">{m.part_number.unwrap_or_else(|| "—".into())}</td>
                                        <td class="mono">{format!("{:.1}, {:.1}", m.x, m.y)}</td>
                                    </tr>
                                }).collect_view()}
                            </tbody>
                        </table>
                    </div>
                }.into_any(),
                "cuts" => view! {
                    <div class="wiring-table-wrap">
                        <table class="wiring-table">
                            <thead>
                                <tr><th>"Designación"</th><th>"Tipo"</th><th>"Placa"</th><th>"Longitud (mm)"</th></tr>
                            </thead>
                            <tbody>
                                {move || cuts.get().into_iter().map(|c| view! {
                                    <tr>
                                        <td class="mono">{c.designation}</td>
                                        <td>{c.role}</td>
                                        <td>{c.plate.unwrap_or_else(|| "—".into())}</td>
                                        <td class="mono">{c.length.map_or_else(|| "—".into(), |l| format!("{l:.1}"))}</td>
                                    </tr>
                                }).collect_view()}
                            </tbody>
                        </table>
                    </div>
                }.into_any(),
                _ => view! {
                    <div class="plate-svg" inner_html=move || drill_svg.get()></div>
                }.into_any(),
            }}
        </div>
    }
}
