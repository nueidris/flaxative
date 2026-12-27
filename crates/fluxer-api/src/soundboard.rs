//! Soundboard: the default and guild sound lists, upload, edit, delete, playing a sound in a
//! voice channel, and downloading the audio a dispatch points at.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use fluxer_proto::{
    CreateSoundboardSoundRequest, SendSoundboardSoundRequest, Snowflake, SoundboardSound,
    SoundboardSoundList, UpdateSoundboardSoundRequest,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry, read_within};
use crate::error::{ApiError, Result};

/// Largest body [`ApiClient::fetch_media`] accepts. The server caps a soundboard sound at
/// 20 MiB and an entrance sound at 1 MiB; anything over this is not one of them.
pub const MAX_MEDIA_BYTES: usize = 32 * 1024 * 1024;

/// `code` of the [`ApiError::Http`] that [`ApiClient::fetch_media`] returns for a body over
/// [`MAX_MEDIA_BYTES`]. It is made by this client, not sent by a server.
const CODE_MEDIA_TOO_LARGE: &str = "MEDIA_TOO_LARGE";

/// A sound file to upload with [`ApiClient::create_soundboard_sound`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoundUpload<'a> {
    /// 2 to 32 characters.
    pub name: &'a str,
    /// MIME type of `audio`: `audio/mpeg`, `audio/ogg`, `audio/mp4` or `audio/wav`.
    pub content_type: &'a str,
    /// The file as it is on disk; at most 20 MiB, 100 ms to 30 s. The server checks all of it.
    pub audio: &'a [u8],
    /// 0 to 1; the server defaults to 1.
    pub volume: Option<f64>,
    /// A custom emoji to show with the sound.
    pub emoji_id: Option<Snowflake>,
    /// A Unicode emoji to show with the sound.
    pub emoji_name: Option<&'a str>,
}

impl ApiClient {
    /// `GET /soundboard-default-sounds`: the built-in sounds, playable in every voice channel.
    /// They have no URL; the fork's list is empty today.
    pub async fn soundboard_default_sounds(&self) -> Result<Vec<SoundboardSound>> {
        let request = self.request(Method::GET, self.api_url("/soundboard-default-sounds"));
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /guilds/{id}/soundboard-sounds`: every sound of the guild (the `items` of the
    /// response).
    pub async fn guild_soundboard_sounds(&self, guild: Snowflake) -> Result<Vec<SoundboardSound>> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/guilds/{guild}/soundboard-sounds")),
        );
        let list: SoundboardSoundList = self.execute_json(request, Retry::Once).await?;
        Ok(list.items)
    }

    /// `POST /guilds/{id}/soundboard-sounds`: uploads a sound and returns it. The file goes
    /// out as a `data:<content type>;base64,` URI in the JSON body. Needs the
    /// create-expressions permission. The exchange is not shown to the observer: its body is
    /// the user's file.
    pub async fn create_soundboard_sound(
        &self,
        guild: Snowflake,
        upload: &SoundUpload<'_>,
    ) -> Result<SoundboardSound> {
        let body = CreateSoundboardSoundRequest {
            name: upload.name.to_owned(),
            sound: format!(
                "data:{};base64,{}",
                upload.content_type,
                STANDARD.encode(upload.audio)
            ),
            volume: upload.volume,
            emoji_id: upload.emoji_id,
            emoji_name: upload.emoji_name.map(str::to_owned),
        };
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/soundboard-sounds")),
            )
            .json(&body);
        self.unobserved().execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{gid}/soundboard-sounds/{sid}`: changes the name, volume or emoji and
    /// returns the sound as it is now.
    pub async fn update_soundboard_sound(
        &self,
        guild: Snowflake,
        sound: Snowflake,
        req: &UpdateSoundboardSoundRequest,
    ) -> Result<SoundboardSound> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/soundboard-sounds/{sound}")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /guilds/{gid}/soundboard-sounds/{sid}` (204).
    pub async fn delete_soundboard_sound(&self, guild: Snowflake, sound: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/soundboard-sounds/{sound}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /channels/{id}/send-soundboard-sound` (204): plays a sound in the voice channel
    /// the caller is connected to. `source_guild_id` is the guild the sound belongs to, `None`
    /// for a default sound. Everyone in the channel, the caller included, then receives
    /// `VOICE_CHANNEL_EFFECT_SEND`.
    ///
    /// Limited to 10 per 10 s per user. A 429 is never repeated here: it surfaces as
    /// [`ApiError::RateLimited`] whose `retry_after` is the cooldown the caller applies.
    pub async fn send_soundboard_sound(
        &self,
        channel_id: Snowflake,
        sound_id: Snowflake,
        source_guild_id: Option<Snowflake>,
    ) -> Result<()> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel_id}/send-soundboard-sound")),
            )
            .json(&SendSoundboardSoundRequest {
                sound_id,
                source_guild_id,
            });
        self.execute_empty(request, Retry::Never).await
    }

    /// Downloads the file at `url`: the `url` of a [`SoundboardSound`], of a
    /// `VOICE_CHANNEL_EFFECT_SEND` or of an `ENTRANCE_SOUND_PLAY`.
    ///
    /// The URL is absolute and points at the instance's media endpoint, usually another
    /// origin, so the request carries neither the token nor the `X-Fluxer-*` headers, and it
    /// is not shown to the [`Observer`](crate::Observer) (the body is binary). Only `http`
    /// and `https` URLs are fetched; anything else, or text that is not a URL, is
    /// [`ApiError::Transport`]. It is not retried.
    ///
    /// A body over [`MAX_MEDIA_BYTES`] is refused without being kept in memory, as
    /// [`ApiError::Http`] with the status the server sent and the code `MEDIA_TOO_LARGE`.
    pub async fn fetch_media(&self, url: &str) -> Result<Bytes> {
        self.fetch_capped(url, MAX_MEDIA_BYTES).await
    }

    /// [`fetch_media`](Self::fetch_media) with a cap of `limit` bytes: `None` for a body over
    /// it (announced or counted), which is not kept (a text attachment's preview, #377).
    pub async fn fetch_media_within(&self, url: &str, limit: usize) -> Result<Option<Bytes>> {
        match self.fetch_capped(url, limit).await {
            Ok(bytes) => Ok(Some(bytes)),
            Err(ApiError::Http {
                code: Some(code), ..
            }) if code == CODE_MEDIA_TOO_LARGE => Ok(None),
            Err(error) => Err(error),
        }
    }

    async fn fetch_capped(&self, url: &str, limit: usize) -> Result<Bytes> {
        let response = self.http().get(url).send().await?;
        let status = response.status();
        if !status.is_success() {
            tracing::debug!(%status, "media download failed");
            // The body is an error page of unknown size; the status says enough.
            return Err(ApiError::from_response(status, response.headers(), &[]));
        }
        read_within(response, limit)
            .await?
            .map(Bytes::from)
            .ok_or_else(|| ApiError::Http {
                status: status.as_u16(),
                code: Some(CODE_MEDIA_TOO_LARGE.to_owned()),
                message: format!("the media file is larger than {limit} bytes"),
            })
    }
}

#[cfg(test)]
mod tests {
    use url::Url;
    use uuid::Uuid;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    #[tokio::test]
    async fn media_over_the_limit_is_refused() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big.mp3"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7_u8; 4097]))
            .mount(&server)
            .await;
        let api = ApiClient::new(Url::parse(&server.uri()).expect("mock URL"), Uuid::nil());
        let url = format!("{}/big.mp3", server.uri());

        let error = api.fetch_capped(&url, 4096).await.expect_err("too large");
        assert!(
            matches!(
                &error,
                ApiError::Http { status: 200, code: Some(code), .. } if code == CODE_MEDIA_TOO_LARGE
            ),
            "{error:?}"
        );
        // Exactly the limit is fine.
        let bytes = api.fetch_capped(&url, 4097).await.expect("at the limit");
        assert_eq!(bytes.len(), 4097);
        // With its own cap: `None` past it, the bytes within it (#377).
        assert_eq!(
            api.fetch_media_within(&url, 4096).await.expect("answered"),
            None
        );
        assert_eq!(
            api.fetch_media_within(&url, 4097)
                .await
                .expect("answered")
                .map(|bytes| bytes.len()),
            Some(4097)
        );
    }
}
