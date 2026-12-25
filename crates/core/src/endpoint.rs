use crate::trim;
use url::Url;

pub const DEFAULT: &str = "http://127.0.0.1:8790";

pub fn local(input: &str) -> Result<String, &'static str> {
    let url = Url::parse(trim(input)).map_err(|_| "地址格式不对，例如 http://127.0.0.1:8790")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("只支持 http 或 https 地址");
    }
    if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
        return Err("只能连接本机服务（127.0.0.1 或 localhost），翻译内容不出本机");
    }
    Ok(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::local;

    #[test]
    fn local_origins_only() {
        assert_eq!(
            local(" http://LOCALHOST:8791/v1 ").unwrap(),
            "http://localhost:8791"
        );
        assert_eq!(local("http://[::1]:8791").unwrap(), "http://[::1]:8791");
        for url in [
            "ftp://127.0.0.1",
            "http://localhost.example.org",
            "http://127.0.0.1@example.org",
            "http://0.0.0.0",
            "not a url",
        ] {
            assert!(local(url).is_err());
        }
    }
}
