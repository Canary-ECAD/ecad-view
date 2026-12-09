//! Panel de seguimiento para jefe de taller y calidad (`/seguimiento`).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderSummaryRow {
    pub orden_id: i64,
    pub revision_id: i64,
    pub espacio_instalacion: String,
    pub tiempo_trabajo_seg: i64,
    pub extremos_hechos: usize,
    pub extremos_comprobados: usize,
    pub piezas_marcadas: usize,
    pub comentarios_abiertos: usize,
}

#[component]
pub fn SeguimientoView() -> impl IntoView {
    let rows = RwSignal::new(Vec::<OrderSummaryRow>::new());
    let err = RwSignal::new(Option::<String>::None);

    #[cfg(target_arch = "wasm32")]
    Effect::new(move |_| {
        leptos::task::spawn_local(async move {
            match crate::wiring::fetch_json::<Vec<OrderSummaryRow>>("/api/orders/progress").await {
                Ok(list) => rows.set(list),
                Err(e) => err.set(Some(e)),
            }
        });
    });

    #[cfg(not(target_arch = "wasm32"))]
    let _ = (rows, err);

    view! {
        <section class="panel pad">
            <h2>"Seguimiento de órdenes"</h2>
            {move || err.get().map(|e| view! { <p class="status">{e}</p> })}
            <div class="wiring-table-wrap">
                <table class="wiring-table">
                    <thead>
                        <tr>
                            <th>"Orden"</th>
                            <th>"Armario"</th>
                            <th>"Extremos hechos"</th>
                            <th>"Comprobados"</th>
                            <th>"Piezas"</th>
                            <th>"Comentarios abiertos"</th>
                            <th>"Tiempo activo"</th>
                            <th>"Informe"</th>
                        </tr>
                    </thead>
                    <tbody>
                        {move || rows.get().into_iter().map(|r| {
                            let pdf_url = format!("/api/orders/{}/report.pdf", r.orden_id);
                            let mins = r.tiempo_trabajo_seg / 60;
                            view! {
                                <tr>
                                    <td>{format!("#{}", r.orden_id)}</td>
                                    <td>{r.espacio_instalacion}</td>
                                    <td>{r.extremos_hechos}</td>
                                    <td>{r.extremos_comprobados}</td>
                                    <td>{r.piezas_marcadas}</td>
                                    <td>{r.comentarios_abiertos}</td>
                                    <td>{format!("{mins} min")}</td>
                                    <td><a class="btn-link" href=pdf_url>"PDF"</a></td>
                                </tr>
                            }
                        }).collect_view()}
                    </tbody>
                </table>
            </div>
        </section>
    }
}
