//! Async WebSocket signaling client (`ws://` in local dev or `wss://` in production).

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

use crate::{validate_peer_id, NetError, SignalingMessage};

/// WebSocket client for peer registration, ICE candidate exchange, and Relay token requests.
pub struct SignalingClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    peer_id: String,
}

impl SignalingClient {
    /// Connects to the signaling server and registers `peer_id`.
    pub async fn connect(url: &str, peer_id: String) -> Result<Self, NetError> {
        if !validate_peer_id(&peer_id) {
            return Err(NetError::InvalidPeerId);
        }

        let (mut ws, _) = connect_async(url).await?;
        let reg = serde_json::to_string(&SignalingMessage::Register {
            peer_id: peer_id.clone(),
        })?;
        ws.send(Message::Text(reg.into())).await?;

        // Wait for Registered confirmation
        while let Some(frame) = ws.next().await {
            let msg = frame?;
            if let Message::Text(text) = msg {
                let parsed: SignalingMessage = serde_json::from_str(&text)?;
                match parsed {
                    SignalingMessage::Registered { .. } => {
                        return Ok(Self { ws, peer_id });
                    }
                    SignalingMessage::Error { message } => {
                        return Err(NetError::Io(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            message,
                        )));
                    }
                    _ => {}
                }
            }
        }

        Err(NetError::SignalingClosed)
    }

    /// Returns this client's registered peer ID.
    pub fn peer_id(&self) -> &str {
        &self.peer_id
    }

    /// Sends a `SignalingMessage` to the server.
    pub async fn send(&mut self, message: &SignalingMessage) -> Result<(), NetError> {
        let json = serde_json::to_string(message)?;
        self.ws.send(Message::Text(json.into())).await?;
        Ok(())
    }

    /// Receives the next `SignalingMessage`, or `None` if the stream closed cleanly.
    pub async fn recv(&mut self) -> Result<Option<SignalingMessage>, NetError> {
        while let Some(frame) = self.ws.next().await {
            match frame? {
                Message::Text(text) => {
                    let parsed: SignalingMessage = serde_json::from_str(&text)?;
                    return Ok(Some(parsed));
                }
                Message::Close(_) => return Ok(None),
                Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
            }
        }
        Ok(None)
    }
}
