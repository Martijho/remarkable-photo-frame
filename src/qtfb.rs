//! Wire format of AppLoad's qtfb framebuffer server (rm-appload `src/qtfb/common.h`).
//!
//! AppLoad (running inside xochitl under xovi) listens on `/tmp/qtfb.sock`
//! (SOCK_SEQPACKET). An app launched with `"qtfb": true` gets a framebuffer key
//! in `$QTFB_KEY`; it sends INIT with that key, gets back a shared-memory key,
//! mmaps `/dev/shm/qtfb_<key>`, writes RGB565 pixels and sends UPDATE. Touch
//! and pen input arrive as USERINPUT messages on the same socket.
//!
//! Layouts below are for 32-bit ARM (int and size_t are 4 bytes):
//!
//! ```c
//! struct ClientMessage { uint8_t type; union { InitMessageContents init;
//!     UpdateRegionMessageContents update; ...; int refreshMode; }; };   // 24 bytes
//! struct ServerMessage { uint8_t type; union { InitMessageResponseContents init;
//!     UserInputContents userInput; ... }; };
//! ```

pub const SOCKET_PATH: &str = "/tmp/qtfb.sock";

pub const MESSAGE_INITIALIZE: u8 = 0;
pub const MESSAGE_UPDATE: u8 = 1;
pub const MESSAGE_USERINPUT: u8 = 4;
pub const MESSAGE_SET_REFRESH_MODE: u8 = 5;

/// rM2 framebuffer: 1404×1872 RGB565.
pub const FBFMT_RM2FB: u8 = 0;
pub const UPDATE_ALL: i32 = 0;
pub const UPDATE_PARTIAL: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum RefreshMode {
    /// Best quality, for photos.
    Content = 3,
    /// Default; good for UI.
    Ui = 4,
}

pub const INPUT_TOUCH_PRESS: i32 = 0x10;
pub const INPUT_PEN_PRESS: i32 = 0x20;

/// Client messages are a u8 type, 3 bytes padding, then a 20-byte union.
pub const CLIENT_MSG_SIZE: usize = 24;

fn client_msg(ty: u8, fields: &[i32]) -> [u8; CLIENT_MSG_SIZE] {
    let mut m = [0u8; CLIENT_MSG_SIZE];
    m[0] = ty;
    for (i, v) in fields.iter().enumerate() {
        m[4 + i * 4..8 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    m
}

pub fn init_msg(framebuffer_key: i32) -> [u8; CLIENT_MSG_SIZE] {
    // InitMessageContents { int framebufferKey; uint8_t framebufferType; }
    let mut m = client_msg(MESSAGE_INITIALIZE, &[framebuffer_key]);
    m[8] = FBFMT_RM2FB;
    m
}

pub fn update_all_msg() -> [u8; CLIENT_MSG_SIZE] {
    // UpdateRegionMessageContents { int type; int x, y, w, h; }
    client_msg(MESSAGE_UPDATE, &[UPDATE_ALL, 0, 0, 0, 0])
}

/// Refresh only a rectangle of the screen (framebuffer pixels).
pub fn update_region_msg(x: i32, y: i32, w: i32, h: i32) -> [u8; CLIENT_MSG_SIZE] {
    client_msg(MESSAGE_UPDATE, &[UPDATE_PARTIAL, x, y, w, h])
}

pub fn refresh_mode_msg(mode: RefreshMode) -> [u8; CLIENT_MSG_SIZE] {
    client_msg(MESSAGE_SET_REFRESH_MODE, &[mode as i32])
}

fn field(buf: &[u8], idx: usize) -> Option<i32> {
    let o = 4 + idx * 4;
    buf.get(o..o + 4)
        .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
}

/// INIT reply: `InitMessageResponseContents { int shmKeyDefined; size_t shmSize; }`.
pub fn parse_init_response(buf: &[u8]) -> Option<(i32, u32)> {
    if buf.first() != Some(&MESSAGE_INITIALIZE) {
        return None;
    }
    Some((field(buf, 0)?, field(buf, 1)? as u32))
}

pub fn shm_path(shm_key: i32) -> String {
    format!("/dev/shm/qtfb_{shm_key}")
}

/// A finger or pen press in framebuffer pixels, from a USERINPUT message
/// (`UserInputContents { int inputType; int devId; int x, y, d; }`).
pub fn parse_press(buf: &[u8]) -> Option<(i32, i32)> {
    if buf.first() != Some(&MESSAGE_USERINPUT) {
        return None;
    }
    let kind = field(buf, 0)?;
    if kind != INPUT_TOUCH_PRESS && kind != INPUT_PEN_PRESS {
        return None;
    }
    Some((field(buf, 2)?, field(buf, 3)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_layout() {
        let m = init_msg(1234567);
        assert_eq!(m[0], MESSAGE_INITIALIZE);
        assert_eq!(&m[1..4], &[0, 0, 0]);
        assert_eq!(i32::from_le_bytes(m[4..8].try_into().unwrap()), 1234567);
        assert_eq!(m[8], FBFMT_RM2FB);
        assert!(m[9..].iter().all(|&b| b == 0));
    }

    #[test]
    fn update_layout() {
        let m = update_all_msg();
        assert_eq!(m[0], MESSAGE_UPDATE);
        assert!(m[1..].iter().all(|&b| b == 0));
        let m = update_region_msg(10, 20, 30, 40);
        let f = |i: usize| i32::from_le_bytes(m[4 + i * 4..8 + i * 4].try_into().unwrap());
        assert_eq!(
            (m[0], f(0), f(1), f(2), f(3), f(4)),
            (MESSAGE_UPDATE, 1, 10, 20, 30, 40)
        );
    }

    #[test]
    fn refresh_layout() {
        let m = refresh_mode_msg(RefreshMode::Content);
        assert_eq!(m[0], MESSAGE_SET_REFRESH_MODE);
        assert_eq!(i32::from_le_bytes(m[4..8].try_into().unwrap()), 3);
    }

    fn server(ty: u8, fields: &[i32]) -> Vec<u8> {
        client_msg(ty, fields).to_vec()
    }

    #[test]
    fn parses_init_response() {
        let r = server(MESSAGE_INITIALIZE, &[42, 5_256_576]);
        assert_eq!(parse_init_response(&r), Some((42, 5_256_576)));
        assert_eq!(
            parse_init_response(&server(MESSAGE_USERINPUT, &[1, 2])),
            None
        );
        assert_eq!(shm_path(42), "/dev/shm/qtfb_42");
    }

    #[test]
    fn parses_presses_only() {
        let touch = server(MESSAGE_USERINPUT, &[INPUT_TOUCH_PRESS, 0, 700, 900, 0]);
        assert_eq!(parse_press(&touch), Some((700, 900)));
        let pen = server(MESSAGE_USERINPUT, &[INPUT_PEN_PRESS, 1, 5, 6, 40]);
        assert_eq!(parse_press(&pen), Some((5, 6)));
        let release = server(MESSAGE_USERINPUT, &[0x11, 0, 700, 900, 0]);
        assert_eq!(parse_press(&release), None);
        assert_eq!(parse_press(&[MESSAGE_USERINPUT, 0, 0]), None);
    }
}
