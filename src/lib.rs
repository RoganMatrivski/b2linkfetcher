use std::str::FromStr;

use itertools::Itertools;
use worker::*;

mod b2;
mod enums;
mod fetcher;

fn get_envvar(env: &Env) -> worker::wasm_bindgen::JsValue {
    env.var("ENV")
        .unwrap_or(worker::Var::from(worker::wasm_bindgen::JsValue::from_str(
            "production",
        )))
        .as_ref()
        .clone()
}

const HELPTEXT: &str = include_str!("./_helptext.txt");

#[event(fetch)]
pub async fn main(req: Request, env: Env, _ctx: worker::Context) -> Result<Response> {
    tracing_worker::init_tracing(if get_envvar(&env) == "production" {
        tracing::Level::INFO
    } else {
        tracing::Level::TRACE
    });

    let resp_notfound = || Response::error("", 404);

    Router::new()
        .get("/", |_, _| Response::error("", 404))
        .get("/h", |_, _| Response::ok(HELPTEXT))
        .get("/help", |_, _| Response::ok(HELPTEXT))
        .get_async("/:bucket_name/*prefix", |req, ctx| async move {
            let url = req.url()?;
            let queries = url.query_pairs().collect::<Vec<_>>();
            let get_query_value = |k: &str| queries.iter().find(|(x, _)| x == k).map(|(_, v)| v);

            // b2str should be `key_id;key`
            let Some(b2str) = get_query_value("b2str") else {
                return resp_notfound();
            };

            // In case of someone lazily pasting their key secret (me)
            // Replace any space with plus sign
            // The string shouldn't have one in the first place
            let b2str = b2str.replace(' ', "+");

            tracing::trace!(?b2str);

            let Some(bucket_name) = ctx.param("bucket_name") else {
                return resp_notfound();
            };

            let Some(prefix) = ctx.param("prefix") else {
                return resp_notfound();
            };

            let Some((key_id, key_secret)) = b2str.split_once(';') else {
                return resp_notfound();
            };

            let auth_duration = get_query_value("auth_duration").and_then(|v| v.parse().ok());

            let Ok(sortby) = enums::SortBy::from_str(
                get_query_value("by").unwrap_or(&std::borrow::Cow::Borrowed("name")),
            ) else {
                return resp_notfound();
            };
            let Ok(sortorder) = enums::SortOrder::from_str(
                get_query_value("order").unwrap_or(&std::borrow::Cow::Borrowed("asc")),
            ) else {
                return resp_notfound();
            };

            let desc = sortorder == enums::SortOrder::Descending;
            let sortfn = |a: &b2::B2DownloadInfo, b: &b2::B2DownloadInfo| {
                let ord = match sortby {
                    enums::SortBy::Name => a.path.cmp(&b.path),
                    enums::SortBy::Size => a.size.cmp(&b.size),
                };

                if desc {
                    ord.reverse()
                } else {
                    ord
                }
            };

            let res = b2::B2Client::auth(key_id, key_secret)
                .await
                .map_err(|e| e.to_string())?
                .get_download_links(bucket_name, prefix, auth_duration)
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .sorted_by(sortfn)
                .map(|x| {
                    anyhow::Ok(
                        [
                            x.url,
                            x.path
                                .parent()
                                .map(|x| format!("\tdir={}", x.to_string_lossy()))
                                .unwrap_or(".".to_string()),
                            x.path
                                .file_name()
                                .map(|x| format!("\tout={}", x.to_string_lossy()))
                                .ok_or_else(|| anyhow::anyhow!("File name is not valid UTF8"))?,
                        ]
                        .join("\n"),
                    )
                })
                .collect::<anyhow::Result<Vec<_>>>()
                .map_err(|e| e.to_string())?
                .join("\n");

            Response::ok(res)
        })
        .run(req, env)
        .await
}
