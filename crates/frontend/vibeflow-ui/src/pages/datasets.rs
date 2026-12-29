//! Datasets and their rows (`FONCTIONNALITES/12_DATASETS.md`).

use crate::auth::denied;
use crate::ui::{Dialog, Empty, Field, Header, Loader, Pager, Text, confirm, icon, s, toasts};
use crate::{api, dom};
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use serde_json::{Value, json};

const PAGE: usize = 20;
const ROWS: usize = 50;

fn total(l: Loader) -> usize {
    l.data
        .with(|d| d.as_ref().and_then(|d| d["total"].as_u64()))
        .unwrap_or(0) as usize
}

/// CSV file chosen in a field, as the `data:` address that the server reads.
#[component]
fn CsvField(file: RwSignal<Option<String>>, headers: RwSignal<bool>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let pick = move |e: leptos::ev::Event| {
        let Some(f) = dom::chosen_files(&e).into_iter().next() else {
            return;
        };
        let n = f.name();
        api::spawn(async move {
            if let Some(url) = dom::file_data_url(&f).await {
                name.set(n.clone());
                file.set(Some(format!("{url},filename:{n}")));
            }
        });
    };
    view! {
        <Field label="Upload CSV" help="Only the first 2 columns will be considered: | Input | Output |">
            <div class="row wrap">
                <label class="btn outline sm">{icon("upload")}"Choose a .csv file"<input type="file" accept=".csv,text/csv" hidden on:change=pick/></label>
                <span class="small grow ellipsis">{move || name.get()}</span>
                <Show when=move || file.with(Option::is_some)><button type="button" class="ib sm" aria-label="Remove the file" on:click=move |_| { file.set(None); name.set(String::new()); }>{icon("x")}</button></Show>
            </div>
        </Field>
        <label class="chk"><input type="checkbox" prop:checked=move || headers.get() on:change=move |e| headers.set(event_target_checked(&e))/>"Treat First Row as headers in the upload file?"</label>
    }
}

// ------------------------------------------------------------------ datasets

#[component]
pub fn Datasets() -> impl IntoView {
    let t = toasts();
    let search = RwSignal::new(String::new());
    let dialog = RwSignal::new(None::<Value>);
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || format!("/datasets?page={}&limit={PAGE}", page.get()));
    let remove = move |r: Value| {
        let id = s(&r, "id");
        confirm().ask(
            "Delete",
            format!("Delete dataset {}?", s(&r, "name")),
            "Delete",
            move || {
                let id = id.clone();
                api::spawn(async move {
                    match api::delete(&format!("/datasets/set/{id}")).await {
                        Ok(_) => {
                            t.ok("Dataset deleted");
                            l.reload();
                        }
                        Err(e) => t.error(format!("Failed to delete Dataset: {e}")),
                    }
                });
            },
        );
    };
    view! {
        <Header title="Datasets" description="Questions and expected answers to test your flows" search=search><button hidden=denied("datasets:create") class="btn primary" on:click=move |_| dialog.set(Some(json!({})))>{icon("plus")}"Add New"</button></Header>
        {move || l.state().unwrap_or_else(|| {
            let q = search.get().to_lowercase();
            let rows: Vec<Value> = l.rows().into_iter().filter(|r| s(r, "name").to_lowercase().contains(&q) || s(r, "description").to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return view! { <Empty icon_name="db" text="No Datasets Yet"/> }.into_any();
            }
            view! { <div class="tw"><table><thead><tr><th>"Name"</th><th>"Description"</th><th>"Rows"</th><th>"Last Updated"</th><th></th></tr></thead><tbody>
                {rows.into_iter().map(|r| { let (a, b) = (r.clone(), r.clone()); let href = format!("/dataset_rows/{}", s(&r, "id")); view! {
                    <tr><td><a href=href.clone()><b>{s(&r, "name")}</b></a></td><td class="muted" style="overflow-wrap:anywhere">{s(&r, "description")}</td><td><a class="chip run" href=href>{r["rowCount"].as_u64().unwrap_or(0)}</a></td><td>{dom::date(&r["updatedDate"])}</td>
                    <td class="act"><button hidden=denied("datasets:update,datasets:create") class="ib sm" aria-label="Edit" title="Edit" on:click=move |_| dialog.set(Some(a.clone()))>{icon("edit")}</button><button hidden=denied("datasets:delete") class="ib sm danger" aria-label="Delete" title="Delete" on:click=move |_| remove(b.clone())>{icon("trash")}</button></td></tr>
                } }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        <Pager page=page total=Signal::derive(move || total(l)) size=PAGE/>
        {move || dialog.get().map(|v| view! { <DatasetDialog row=v on_close=move |saved: bool| { dialog.set(None); if saved { l.reload(); } }/> })}
    }
}

#[component]
fn DatasetDialog(row: Value, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&row, "id"));
    let (name, description) = (
        RwSignal::new(s(&row, "name")),
        RwSignal::new(s(&row, "description")),
    );
    let (file, headers) = (RwSignal::new(None::<String>), RwSignal::new(false));
    let busy = RwSignal::new(false);
    let creating = id.with_value(String::is_empty);
    let save = move |_| {
        let mut body = json!({"name": name.get_untracked().trim(), "description": description.get_untracked()});
        if let Some(f) = file.get_untracked() {
            body["csvFile"] = json!(f);
            body["firstRowHeaders"] = json!(headers.get_untracked());
        }
        let id = id.get_value();
        busy.set(true);
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/datasets/set", body).await
            } else {
                api::put(&format!("/datasets/set/{id}"), body).await
            };
            busy.set(false);
            match r {
                Ok(_) => {
                    t.ok(if id.is_empty() {
                        "New Dataset added"
                    } else {
                        "Dataset saved"
                    });
                    on_close.run(true);
                }
                Err(e) => t.error(format!("Failed to save Dataset: {e}")),
            }
        });
    };
    view! {
        <Dialog title=if creating { "Add Dataset" } else { "Edit Dataset" } on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || busy.get() || name.with(|n| n.trim().is_empty()) on:click=save>{if creating { "Add" } else { "Save" }}</button> }>
            <Field label="Name" required=true><Text value=name/></Field>
            <Field label="Description"><textarea class="input" rows="3" prop:value=move || description.get() on:input=move |e| description.set(event_target_value(&e))></textarea></Field>
            {creating.then(|| view! { <CsvField file=file headers=headers/> })}
        </Dialog>
    }
}

// ------------------------------------------------------------------ rows

#[component]
pub fn DatasetRows() -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(
        use_params_map()
            .with_untracked(|p| p.get("id"))
            .unwrap_or_default(),
    );
    let page = RwSignal::new(1usize);
    let l = Loader::new(move || {
        format!(
            "/datasets/set/{}?page={}&limit={ROWS}",
            id.get_value(),
            page.get()
        )
    });
    let selected = RwSignal::new(Vec::<String>::new());
    let (row_dialog, upload) = (RwSignal::new(None::<Value>), RwSignal::new(false));
    let dragged = RwSignal::new(None::<usize>);
    let rows = move || {
        l.data.with(|d| {
            d.as_ref()
                .and_then(|d| d["rows"].as_array().cloned())
                .unwrap_or_default()
        })
    };
    let field = move |k: &'static str| {
        l.data
            .with(|d| d.as_ref().map(|d| s(d, k)).unwrap_or_default())
    };
    let refresh = move || {
        selected.set(vec![]);
        l.reload();
    };
    let remove_selected = move |_| {
        let ids = selected.get_untracked();
        confirm().ask(
            "Delete",
            format!("Delete {} dataset items?", ids.len()),
            "Delete",
            move || {
                let ids = ids.clone();
                api::spawn(async move {
                    match api::patch("/datasets/rows", json!({"ids": ids})).await {
                        Ok(_) => {
                            t.ok("Dataset Items deleted");
                            refresh();
                        }
                        Err(e) => t.error(format!("Failed to delete Dataset Items: {e}")),
                    }
                });
            },
        );
    };
    // The rows of the page take, in their new order, the numbers that they had.
    let drop_on = move |to: usize| {
        let Some(from) = dragged.get_untracked() else {
            return;
        };
        dragged.set(None);
        if from == to {
            return;
        }
        let mut list = rows();
        let mut numbers: Vec<i64> = list
            .iter()
            .map(|r| r["sequenceNo"].as_i64().unwrap_or(0))
            .collect();
        numbers.sort_unstable();
        let moved = list.remove(from);
        list.insert(to, moved);
        let order: Vec<Value> = list
            .iter()
            .zip(numbers)
            .map(|(r, n)| json!({"id": r["id"], "sequenceNo": n}))
            .collect();
        api::spawn(async move {
            match api::post(
                "/datasets/reorder",
                json!({"datasetId": id.get_value(), "rows": order}),
            )
            .await
            {
                Ok(_) => l.reload(),
                Err(e) => t.error(format!("Failed to reorder Dataset Items: {e}")),
            }
        });
    };
    let can_edit = move || !denied("datasets:update,datasets:create");
    view! {
        // The title follows the name, known once the dataset is read.
        {move || view! {
            <Header title=format!("Dataset : {}", field("name")) description=field("description")>
                <a class="btn text" href="/datasets">{icon("back")}"Datasets"</a>
                <Show when=move || selected.with(|s| !s.is_empty()) && !denied("datasets:delete")><button class="btn outline danger" on:click=remove_selected>{icon("trash")}{move || format!("Delete ({})", selected.with(Vec::len))}</button></Show>
                <button hidden=!can_edit() class="btn outline" on:click=move |_| upload.set(true)>{icon("upload")}"Upload CSV"</button>
                <button hidden=!can_edit() class="btn primary" on:click=move |_| row_dialog.set(Some(json!({})))>{icon("plus")}"New Item"</button>
            </Header>
        }}
        {move || l.state().unwrap_or_else(|| {
            let list = rows();
            if list.is_empty() {
                return view! { <Empty icon_name="list" text="No Dataset Items Yet"/> }.into_any();
            }
            let ids: Vec<String> = list.iter().map(|r| s(r, "id")).collect();
            let all = ids.clone();
            view! { <div class="tw"><table><thead><tr>
                <th style="width:36px"><input type="checkbox" aria-label="Select all" prop:checked=move || selected.with(|s| !all.is_empty() && all.iter().all(|i| s.contains(i))) on:change={ let ids = ids.clone(); move |e| selected.set(if event_target_checked(&e) { ids.clone() } else { vec![] }) }/></th>
                <th style="width:30px"></th><th>"Input"</th><th>"Expected Output"</th><th></th></tr></thead><tbody>
                {list.into_iter().enumerate().map(|(i, r)| { let rid = s(&r, "id"); let (a, b, c) = (rid.clone(), rid.clone(), r.clone()); view! {
                    <tr draggable=move || if can_edit() { "true" } else { "false" } class:dragging=move || dragged.get() == Some(i)
                        on:dragstart=move |_| dragged.set(Some(i)) on:dragend=move |_| dragged.set(None)
                        on:dragover=move |e| e.prevent_default() on:drop=move |e| { e.prevent_default(); drop_on(i); }>
                        <td><input type="checkbox" aria-label="Select" prop:checked=move || selected.with(|s| s.contains(&a)) on:change=move |e| { let on = event_target_checked(&e); let b = b.clone(); selected.update(|s| { s.retain(|x| *x != b); if on { s.push(b); } }); }/></td>
                        <td class="muted" title="Drag to reorder" style="cursor:grab">"⠿"</td>
                        <td style="overflow-wrap:anywhere;white-space:pre-wrap">{s(&r, "input")}</td><td style="overflow-wrap:anywhere;white-space:pre-wrap">{s(&r, "output")}</td>
                        <td class="act"><button hidden=!can_edit() class="ib sm" aria-label="Edit" title="Edit" on:click=move |_| row_dialog.set(Some(c.clone()))>{icon("edit")}</button></td>
                    </tr>
                } }).collect_view()}
            </tbody></table></div> }.into_any()
        })}
        <Pager page=page total=Signal::derive(move || total(l)) size=ROWS/>
        {move || row_dialog.get().map(|v| view! { <RowDialog row=v dataset=id.get_value() on_close=move |saved: bool| { row_dialog.set(None); if saved { refresh(); } }/> })}
        {move || upload.get().then(|| view! { <UploadDialog dataset=id.get_value() on_close=move |saved: bool| { upload.set(false); if saved { refresh(); } }/> })}
    }
}

#[component]
fn RowDialog(row: Value, dataset: String, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let id = StoredValue::new(s(&row, "id"));
    let dataset = StoredValue::new(dataset);
    let (input, output) = (
        RwSignal::new(s(&row, "input")),
        RwSignal::new(s(&row, "output")),
    );
    let creating = id.with_value(String::is_empty);
    let save = move |_| {
        let body = json!({"datasetId": dataset.get_value(), "input": input.get_untracked(), "output": output.get_untracked()});
        let id = id.get_value();
        api::spawn(async move {
            let r = if id.is_empty() {
                api::post("/datasets/rows", body).await
            } else {
                api::put(&format!("/datasets/rows/{id}"), body).await
            };
            match r {
                Ok(_) => {
                    t.ok(if id.is_empty() {
                        "New Row added for the given Dataset"
                    } else {
                        "Dataset Row saved"
                    });
                    on_close.run(true);
                }
                Err(e) => t.error(format!("Failed to save Dataset Row: {e}")),
            }
        });
    };
    let empty = move || input.with(|v| v.trim().is_empty()) || output.with(|v| v.trim().is_empty());
    view! {
        <Dialog title=if creating { "Add Item" } else { "Edit Item" } on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=empty on:click=save>{if creating { "Add" } else { "Save" }}</button> }>
            <Field label="Input" required=true><textarea class="input" rows="5" prop:value=move || input.get() on:input=move |e| input.set(event_target_value(&e))></textarea></Field>
            <Field label="Expected Output" required=true><textarea class="input" rows="5" prop:value=move || output.get() on:input=move |e| output.set(event_target_value(&e))></textarea></Field>
        </Dialog>
    }
}

#[component]
fn UploadDialog(dataset: String, #[prop(into)] on_close: Callback<bool>) -> impl IntoView {
    let t = toasts();
    let dataset = StoredValue::new(dataset);
    let (file, headers) = (RwSignal::new(None::<String>), RwSignal::new(false));
    let busy = RwSignal::new(false);
    let save = move |_| {
        let body = json!({"datasetId": dataset.get_value(), "csvFile": file.get_untracked(), "firstRowHeaders": headers.get_untracked()});
        busy.set(true);
        api::spawn(async move {
            let r = api::post("/datasets/rows", body).await;
            busy.set(false);
            match r {
                Ok(v) => {
                    t.ok(format!(
                        "{} rows added to the Dataset",
                        v["added"].as_u64().unwrap_or(0)
                    ));
                    on_close.run(true);
                }
                Err(e) => t.error(format!("Failed to upload the CSV file: {e}")),
            }
        });
    };
    view! {
        <Dialog title="Upload CSV" on_close=move |()| on_close.run(false) footer=move || view! { <button class="btn text" on:click=move |_| on_close.run(false)>"Cancel"</button><button class="btn primary" disabled=move || busy.get() || file.with(Option::is_none) on:click=save>"Upload"</button> }>
            <p class="muted">"The rows of the file are added at the end of the dataset."</p>
            <CsvField file=file headers=headers/>
        </Dialog>
    }
}
