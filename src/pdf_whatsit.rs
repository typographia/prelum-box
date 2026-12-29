//! Internal whatsits for pdfTeX's PDF-output primitives.
//!
//! The box model has one extensible whatsit, [`crate::Node::Special`].  PDF
//! output needs a few zero-size nodes whose meaning is private to the engine
//! and the scene walker, so they travel in a special under a marker no
//! document's `\special` uses.

/// Marker bytes at the start of every internal PDF whatsit.
pub const PREFIX: &[u8] = b"\0prelum-pdf\0";

use crate::{Glue, Order};

/// The action a `\pdfcolorstack` whatsit performs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorStackCommand {
    Set,
    Push,
    Pop,
    Current,
}

impl ColorStackCommand {
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::Set => b's',
            Self::Push => b'p',
            Self::Pop => b'o',
            Self::Current => b'c',
        }
    }
}

/// The mode of a `\pdfliteral` whatsit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiteralMode {
    SetOrigin,
    DirectPage,
    DirectAlways,
}

impl LiteralMode {
    #[must_use]
    pub const fn byte(self) -> u8 {
        match self {
            Self::SetOrigin => 0,
            Self::DirectPage => 1,
            Self::DirectAlways => 2,
        }
    }

    #[must_use]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::SetOrigin),
            1 => Some(Self::DirectPage),
            2 => Some(Self::DirectAlways),
            _ => None,
        }
    }
}

/// A pdfTeX PDF-extension whatsit that carries a directive rather than data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PdfExtension {
    InterwordSpaceOn,
    InterwordSpaceOff,
    FakeSpace,
    RunningLinkOff,
    RunningLinkOn,
    SnapRefPoint,
    SnapYComp(i32),
    EndThread,
    SnapY(Glue),
}

/// A decoded internal PDF whatsit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PdfWhat<'a> {
    Save,
    Restore,
    SetMatrix(&'a [u8]),
    Literal { mode: LiteralMode, data: &'a [u8] },
    ColorStack {
        stack: i32,
        command: ColorStackCommand,
        data: &'a [u8],
    },
    Dest(&'a [u8]),
    Extension(PdfExtension),
    RefObj(&'a [u8]),
    Thread {
        start: bool,
        named: bool,
        id: &'a [u8],
    },
}

/// Encode `\pdfsave`.
#[must_use]
pub fn save() -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'S');
    out
}

/// Encode `\pdfrestore`.
#[must_use]
pub fn restore() -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'R');
    out
}

/// Encode `\pdfsetmatrix`.
#[must_use]
pub fn set_matrix(data: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'M');
    out.extend_from_slice(data);
    out
}

/// Encode `\pdfliteral`.
#[must_use]
pub fn literal(mode: LiteralMode, data: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'L');
    out.push(mode.byte());
    out.extend_from_slice(data);
    out
}

/// Encode `\pdfcolorstack`.
#[must_use]
pub fn colorstack(stack: i32, command: ColorStackCommand, data: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'C');
    out.extend_from_slice(&stack.to_le_bytes());
    out.push(command.byte());
    out.extend_from_slice(data);
    out
}

/// Encode `\pdfdest` with its already-rendered name and destination
/// keywords, which is also what `\showbox` prints.
#[must_use]
pub fn dest(descriptor: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'D');
    out.extend_from_slice(descriptor);
    out
}

/// Encode `\pdfrefobj` with the body of the object it references.
#[must_use]
pub fn ref_obj(data: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'O');
    out.extend_from_slice(data);
    out
}

/// Encode `\pdfthread`/`\pdfstartthread` with its optional identifier.
#[must_use]
pub fn thread(start: bool, named: bool, id: &[u8]) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'T');
    out.push(u8::from(start) | (u8::from(named) << 1));
    out.extend_from_slice(id);
    out
}

/// Encode one of pdfTeX's extension whatsits (`pdftex.web:35177-35447`).
#[must_use]
pub fn extension(extension: PdfExtension) -> Vec<u8> {
    let mut out = PREFIX.to_vec();
    out.push(b'E');
    let kind = match extension {
        PdfExtension::InterwordSpaceOn => 0,
        PdfExtension::InterwordSpaceOff => 1,
        PdfExtension::FakeSpace => 2,
        PdfExtension::RunningLinkOff => 3,
        PdfExtension::RunningLinkOn => 4,
        PdfExtension::SnapRefPoint => 5,
        PdfExtension::SnapYComp(_) => 6,
        PdfExtension::EndThread => 7,
        PdfExtension::SnapY(_) => 8,
    };
    out.push(kind);
    match extension {
        PdfExtension::SnapYComp(ratio) => out.extend_from_slice(&ratio.to_le_bytes()),
        PdfExtension::SnapY(glue) => {
            out.extend_from_slice(&glue.width.to_le_bytes());
            out.extend_from_slice(&glue.stretch.to_le_bytes());
            out.extend_from_slice(&glue.shrink.to_le_bytes());
            out.push(glue.stretch_order.index() as u8);
            out.push(glue.shrink_order.index() as u8);
        }
        _ => {}
    }
    out
}

/// Decode an internal PDF whatsit, if `bytes` is one.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<PdfWhat<'_>> {
    let rest = bytes.strip_prefix(PREFIX)?;
    let (&tag, rest) = rest.split_first()?;
    match tag {
        b'S' if rest.is_empty() => Some(PdfWhat::Save),
        b'R' if rest.is_empty() => Some(PdfWhat::Restore),
        b'M' => Some(PdfWhat::SetMatrix(rest)),
        b'L' => {
            let (&mode, data) = rest.split_first()?;
            Some(PdfWhat::Literal {
                mode: LiteralMode::from_byte(mode)?,
                data,
            })
        }
        b'C' => {
            let (number, rest) = rest.split_first_chunk::<4>()?;
            let stack = i32::from_le_bytes(*number);
            let (&command, data) = rest.split_first()?;
            let command = match command {
                b's' => ColorStackCommand::Set,
                b'p' => ColorStackCommand::Push,
                b'o' => ColorStackCommand::Pop,
                b'c' => ColorStackCommand::Current,
                _ => return None,
            };
            Some(PdfWhat::ColorStack {
                stack,
                command,
                data,
            })
        }
        b'D' => Some(PdfWhat::Dest(rest)),
        b'E' => {
            let (&kind, payload) = rest.split_first()?;
            let extension = match kind {
                0 if payload.is_empty() => PdfExtension::InterwordSpaceOn,
                1 if payload.is_empty() => PdfExtension::InterwordSpaceOff,
                2 if payload.is_empty() => PdfExtension::FakeSpace,
                3 if payload.is_empty() => PdfExtension::RunningLinkOff,
                4 if payload.is_empty() => PdfExtension::RunningLinkOn,
                5 if payload.is_empty() => PdfExtension::SnapRefPoint,
                6 => {
                    let bytes: [u8; 4] = payload.try_into().ok()?;
                    PdfExtension::SnapYComp(i32::from_le_bytes(bytes))
                }
                7 if payload.is_empty() => PdfExtension::EndThread,
                8 => {
                    if payload.len() != 14 {
                        return None;
                    }
                    let width = i32::from_le_bytes(payload[0..4].try_into().ok()?);
                    let stretch = i32::from_le_bytes(payload[4..8].try_into().ok()?);
                    let shrink = i32::from_le_bytes(payload[8..12].try_into().ok()?);
                    let stretch_order =
                        *Order::ALL.get(usize::from(payload[12]))?;
                    let shrink_order =
                        *Order::ALL.get(usize::from(payload[13]))?;
                    PdfExtension::SnapY(Glue {
                        width,
                        stretch,
                        shrink,
                        stretch_order,
                        shrink_order,
                        name: None,
                    })
                }
                _ => return None,
            };
            Some(PdfWhat::Extension(extension))
        }
        b'O' => Some(PdfWhat::RefObj(rest)),
        b'T' => {
            let (&flags, id) = rest.split_first()?;
            if flags & !0b11 != 0 {
                return None;
            }
            Some(PdfWhat::Thread {
                start: flags & 1 != 0,
                named: flags & 2 != 0,
                id,
            })
        }
        _ => None,
    }
}
