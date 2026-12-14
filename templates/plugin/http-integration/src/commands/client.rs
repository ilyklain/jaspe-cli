use crate::sdk::{Failure, HttpRequest, HttpResponse, Request, Result, Transport};

pub fn join_url(base: &str, path: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

pub struct Client<'a> {
    base_url: String,
    token: Option<String>,
    transport: &'a dyn Transport,
}

impl<'a> Client<'a> {
    pub fn from_request(request: &Request, transport: &'a dyn Transport) -> Result<Self> {
        let base_url = request
            .config_str("base_url")
            .ok_or_else(|| Failure::new("config", "the `base_url` option is not set"))?
            .to_string();
        if !base_url.starts_with("https://") && !base_url.starts_with("http://") {
            return Err(Failure::new("config", format!("`{base_url}` is not an http(s) URL"))
                .with_hint("set `base_url` under [plugins.<name>] in jaspe.toml"));
        }
        Ok(Self {
            base_url,
            token: request.env.get("API_TOKEN").filter(|t| !t.is_empty()).cloned(),
            transport,
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn has_token(&self) -> bool {
        self.token.is_some()
    }

    fn prepare(&self, mut request: HttpRequest) -> HttpRequest {
        request = request.header("Accept", "application/json");
        if let Some(token) = &self.token {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        request
    }

    pub fn get(&self, path: &str) -> Result<HttpResponse> {
        self.transport.send(&self.prepare(HttpRequest::get(join_url(&self.base_url, path))))
    }

    pub fn post_json(&self, path: &str, body: &str) -> Result<HttpResponse> {
        let request = HttpRequest::post(join_url(&self.base_url, path), body).header("Content-Type", "application/json");
        self.transport.send(&self.prepare(request))
    }
}
