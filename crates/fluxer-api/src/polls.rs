//! Polls (`fork:fluxer_docs/src/content/docs/http-api/polls.mdx`): vote, who voted, and ending
//! the user's own poll. A poll is created with the message that carries it
//! ([`SendMessageRequest::poll`](fluxer_proto::SendMessageRequest)).

use fluxer_proto::models::{PollVoteRequest, PollVoters};
use fluxer_proto::{Message, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `/channels/{c}/polls/{m}{rest}` under the API prefix.
    fn poll_url(&self, channel: Snowflake, message: Snowflake, rest: &str) -> String {
        self.api_url(&format!("/channels/{channel}/polls/{message}{rest}"))
    }

    /// `PUT …/answers/@me` (204): the user votes for exactly `answers`; none takes the vote
    /// back. Sent without `session_id`, so this session gets the vote events too.
    pub async fn vote_poll(
        &self,
        channel: Snowflake,
        message: Snowflake,
        answers: Vec<u32>,
    ) -> Result<()> {
        let request = self
            .request(Method::PUT, self.poll_url(channel, message, "/answers/@me"))
            .json(&PollVoteRequest {
                answer_ids: answers,
            });
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET …/answers/{answer}?limit=&after=`: one page of who voted for `answer`, by user id.
    /// `limit` is 1–100; `after` is the last user of the previous page. A page shorter than
    /// `limit` is the last.
    pub async fn poll_voters(
        &self,
        channel: Snowflake,
        message: Snowflake,
        answer: u32,
        after: Option<Snowflake>,
        limit: u8,
    ) -> Result<PollVoters> {
        let mut request = self
            .request(
                Method::GET,
                self.poll_url(channel, message, &format!("/answers/{answer}")),
            )
            .query(&[("limit", limit.to_string())]);
        if let Some(after) = after {
            request = request.query(&[("after", after.to_string())]);
        }
        self.execute_json(request, Retry::Once).await
    }

    /// `POST …/expire`: ends the user's own poll; the message with the poll closed. The final
    /// counts follow in a `MESSAGE_UPDATE`.
    pub async fn end_poll(&self, channel: Snowflake, message: Snowflake) -> Result<Message> {
        let request = self.request(Method::POST, self.poll_url(channel, message, "/expire"));
        self.execute_json(request, Retry::Never).await
    }
}
