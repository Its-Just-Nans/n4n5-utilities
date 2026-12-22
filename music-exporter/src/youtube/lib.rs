//! Youtube platform implementation
//! Useful link https://developers.google.com/youtube/v3/docs/playlistItems#resource

use reqwest::Client;
use std::{future::Future, pin::Pin};

use super::types::{APIResponse, GoogleAccessToken, PlaylistItems};
use crate::{
    Music, MusicExporter, Platform, custom_env,
    errors::MusicExporterError,
    oauth::listen_for_code,
    utils::{DownloadOptions, input_env},
    youtube::types::YoutubeResponse,
};

/// Youtube platform
#[derive(Default)]
pub struct YoutubePlatform {
    /// API key
    api_key: Option<String>,

    /// Authorization token
    authorization: String,

    /// custom playlist id
    playlist_id: Option<String>,
}

/// Youtube redirect URI
const YOUTUBE_REDIRECT_URI: &str = "http://localhost:8000";

impl YoutubePlatform {
    /// Get the liked playlist id
    /// # Errors
    /// If the request fails
    async fn get_liked_playlist_id(&self) -> Result<String, MusicExporterError> {
        let mut params = vec![
            ("part", "snippet,contentDetails,statistics"),
            ("mine", "true"),
        ];

        if let Some(api_key) = self.api_key.as_deref() {
            params.push(("key", api_key));
        }
        let authorize_url = url::Url::parse_with_params(
            "https://youtube.googleapis.com/youtube/v3/channels",
            params,
        )?;
        let resp = Client::new()
            .get(authorize_url)
            .header("Authorization", format!("Bearer {}", self.authorization))
            .header("Accept", "application/json")
            .send()
            .await?;
        let json_response = match resp.status() {
            reqwest::StatusCode::OK => resp.json::<APIResponse>().await?,
            err => {
                return Err(MusicExporterError::new(format!(
                    "Failed to get of the liked playlist {}",
                    err
                )));
            }
        };
        match json_response.items.first() {
            Some(first_playlist) => Ok(first_playlist
                .content_details
                .related_playlists
                .likes
                .clone()),
            None => Err(MusicExporterError::new("Cannot get liked playlist")),
        }
    }

    /// Get the authorization token from the code
    /// # Errors
    /// If the request fails
    async fn code_to_token(
        id_client: &str,
        id_client_secret: &str,
        code: &str,
    ) -> Result<String, MusicExporterError> {
        let resp = Client::new()
            .post("https://oauth2.googleapis.com/token")
            .header("Accept", "application/json")
            .form(&[
                ("code", code),
                ("client_id", id_client),
                ("client_secret", id_client_secret),
                ("redirect_uri", YOUTUBE_REDIRECT_URI),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await?;
        let json_response = resp.json::<GoogleAccessToken>().await?;
        Ok(json_response.access_token)
    }

    /// Clean the author
    fn clean_author(author: &Option<String>) -> String {
        author
            .clone()
            .unwrap_or_else(|| "Unknown".to_string())
            .replace(" - Topic", "")
    }

    /// Clean the title
    fn clean_title(title: &str) -> String {
        let mut parentheses = None;
        let mut acc = None;
        let parts = title.bytes().enumerate().map(|(idx, c)| match c {
            b'(' => {
                parentheses = Some(idx);
                None
            }
            b'[' => {
                acc = Some(idx);
                None
            }
            b']' => {
                if let Some(i) = acc {
                    acc = None;
                    Some(title[i..idx + 1].to_string())
                } else {
                    None
                }
            }
            b')' => {
                if let Some(i) = parentheses {
                    parentheses = None;
                    Some(title[i..idx + 1].to_string())
                } else {
                    None
                }
            }
            _ => None,
        });
        let mut cleaned_title = title.to_string();
        for part in parts.flatten() {
            if part.to_lowercase().contains("offic") {
                let to_replace = format!(" {}", part);
                cleaned_title = cleaned_title.replace(&to_replace, "");
            }
        }
        cleaned_title
    }

    /// Get video from URL
    pub(crate) async fn get_video(url: &str) -> Result<Music, MusicExporterError> {
        let Ok(api_key) = std::env::var(custom_env!("YOUTUBE_API_KEY")) else {
            return Err(format!("No {} found in env", custom_env!("YOUTUBE_API_KEY")).into());
        };
        let video_id = extract_video_id(url).ok_or("Invalid YouTube URL")?;

        let client = reqwest::Client::new();

        let api_resp = client
            .get("https://www.googleapis.com/youtube/v3/videos")
            .query(&[
                ("part", "snippet,statistics"),
                ("id", &video_id),
                ("key", &api_key),
            ])
            .send()
            .await?
            .error_for_status()?
            .json::<YoutubeResponse>()
            .await?;
        let Some(item) = api_resp.items.first() else {
            return Err("Video not found".into());
        };

        let music = Music {
            title: Self::clean_title(&item.snippet.title),
            author: Self::clean_author(&Some(&item.snippet.channel_title).cloned()),
            thumbnail: Some(format!(
                "https://img.youtube.com/vi/{}/default.jpg",
                item.id
            )),
            url: Some(format!("https://www.youtube.com/watch?v={}", item.id)),
            date: Some(item.snippet.published_at.clone()),
            album: None,
        };

        Ok(music)
    }

    /// Get the playlist items
    /// # Errors
    /// If the request fails
    async fn get_playlist_items(
        &self,
        playlist_id: &str,
        page_token: Option<String>,
    ) -> Result<(Vec<Music>, Option<String>), MusicExporterError> {
        let mut params = vec![("playlistId", playlist_id)];

        if let Some(api_key) = self.api_key.as_deref() {
            params.push(("key", api_key));
        }
        let url = url::Url::parse_with_params(
            "https://youtube.googleapis.com/youtube/v3/playlistItems?part=snippet%2CcontentDetails&maxResults=50",
            params,
        )?;
        let resp = Client::new()
            .get(url)
            .header("Authorization", format!("Bearer {}", self.authorization))
            .header("Accept", "application/json")
            .query(&[("pageToken", page_token.unwrap_or_default())])
            .send()
            .await?;
        let json_response = match resp.status() {
            reqwest::StatusCode::OK => {
                // on success, parse our JSON to an APIResponse
                resp.json::<PlaylistItems>().await?
            }
            err => {
                return Err(MusicExporterError::new(format!(
                    "Failed to get response for the playlist items {}",
                    err
                )));
            }
        };
        let items = json_response
            .items
            .iter()
            .map(|item| {
                let author = Self::clean_author(&item.snippet.video_owner_channel_title);
                Music {
                    title: Self::clean_title(&item.snippet.title),
                    author,
                    thumbnail: Some(format!(
                        "https://img.youtube.com/vi/{}/default.jpg",
                        item.snippet.resource_id.video_id
                    )),
                    url: Some(format!(
                        "https://www.youtube.com/watch?v={}",
                        item.snippet.resource_id.video_id
                    )),
                    date: Some(item.snippet.published_at.clone()),
                    album: None,
                }
            })
            .collect();
        log::info!("Next page token: {:?}", json_response.next_page_token);
        Ok((items, json_response.next_page_token))
    }
}

impl Platform for YoutubePlatform {
    fn try_new(
        _music_exp: &MusicExporter,
        download_opt: &DownloadOptions,
    ) -> Pin<Box<dyn Future<Output = Result<Self, MusicExporterError>> + Send>> {
        let playlist_id = download_opt.youtube_playlist_id.clone();
        let expose_host = download_opt.expose_host;
        Box::pin(async move {
            let api_key = if let Ok(val) = std::env::var(custom_env!("YOUTUBE_API_KEY")) {
                Some(val)
            } else {
                log::warn!("No {} found in env", custom_env!("YOUTUBE_API_KEY"));
                None
            };
            let id_client = input_env(
                "Please enter the youtube developer app 'id_client'",
                custom_env!("YOUTUBE_ID_CLIENT"),
            )?;
            let id_client_secret = input_env(
                "Please enter the youtube developer app 'id_client_secret'",
                custom_env!("YOUTUBE_ID_CLIENT_SECRET"),
            )?;
            let scope = "https://www.googleapis.com/auth/youtube.readonly";
            let url_oauth = format!(
                "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&scope={}&response_type=code",
                id_client.clone(),
                YOUTUBE_REDIRECT_URI,
                scope
            );
            // start the server in a thread
            let srv = listen_for_code(8000, expose_host);
            println!(
                "Please go to this url to get the authorization token (or hit CTRCL+C): {}",
                url_oauth
            );
            match srv.await {
                Ok(resp) => {
                    let authorization =
                        YoutubePlatform::code_to_token(&id_client, &id_client_secret, &resp.code)
                            .await?;
                    Ok(Self {
                        api_key,
                        authorization,
                        playlist_id,
                    })
                }
                Err(_) => Err(MusicExporterError::new("Failed to get the code")),
            }
        })
    }

    fn get_list<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Music>, MusicExporterError>> + Send + 'a>> {
        Box::pin(async {
            let playlist_id = if let Some(play_id) = &self.playlist_id {
                log::info!("Using custom id: {}", play_id);
                play_id.clone()
            } else {
                let liked_playlist_id = self.get_liked_playlist_id().await?;
                log::info!("Liked playlist id: {}", liked_playlist_id);
                liked_playlist_id
            };
            let mut items = Vec::new();
            let mut page_token = None;
            loop {
                let (new_items, new_page_token) =
                    self.get_playlist_items(&playlist_id, page_token).await?;
                items.extend(new_items);
                page_token = new_page_token;
                if page_token.is_none() {
                    break;
                }
            }
            Ok(items)
        })
    }
}

/// Extract video
fn extract_video_id(input: &str) -> Option<String> {
    let url = url::Url::parse(input).ok()?;

    match url.host_str()? {
        "youtu.be" => url.path_segments()?.next().map(String::from),
        "www.youtube.com" | "youtube.com" | "m.youtube.com" => {
            if url.path() == "/watch" {
                url.query_pairs()
                    .find(|(key, _)| key == "v")
                    .map(|(_, value)| value.into_owned())
            } else {
                url.path_segments()?.nth(1).map(String::from).filter(|_id| {
                    matches!(
                        url.path_segments().and_then(|mut s| s.next()),
                        Some("shorts" | "embed" | "live")
                    )
                })
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test the clean_title function
    /// # Panics
    /// If the assertion fails
    #[test]
    fn test_clean_title() {
        let title = "title (feat. artist)";
        assert_eq!(YoutubePlatform::clean_title(title), "title (feat. artist)");
        let title = "title (audio officiel)";
        assert_eq!(YoutubePlatform::clean_title(title), "title");
        let title = "title [new]";
        assert_eq!(YoutubePlatform::clean_title(title), "title [new]");
        let title = "title [official video]";
        assert_eq!(YoutubePlatform::clean_title(title), "title");
    }
}
