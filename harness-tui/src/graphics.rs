//! Kitty uses cursor placements in a terminal and Unicode placeholders in tmux.
use std::io::{self, Write};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::DynamicImage;
use ratatui::layout::Rect;
use ratatui::{Frame, style::Color};
use ratatui_image::{
    FontSize, Resize, ResizeEncodeRender,
    protocol::{StatefulProtocol, StatefulProtocolType, kitty::StatefulKitty},
};

#[derive(Clone, Copy)]
pub(crate) struct Graphics {
    cell: FontSize,
    tmux: bool,
    id: u32,
}

impl Graphics {
    pub(crate) fn query(out: &mut impl Write) -> io::Result<()> {
        const QUERY: &str = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";
        if std::env::var_os("TMUX").is_some() {
            write!(out, "\x1bPtmux;{}\x1b\\", QUERY.replace('\x1b', "\x1b\x1b"))?;
        } else {
            out.write_all(QUERY.as_bytes())?;
        }
        out.flush()
    }

    /// Called when the input reader receives the terminal's positive reply.
    pub(crate) fn confirmed() -> Self {
        let tmux = std::env::var_os("TMUX").is_some();
        let cell = crossterm::terminal::window_size()
            .ok()
            .and_then(|s| {
                let cell = FontSize::new(
                    s.width.checked_div(s.columns)?,
                    s.height.checked_div(s.rows)?,
                );
                (cell.width > 0 && cell.height > 0).then_some(cell)
            })
            .unwrap_or(FontSize::new(8, 16));
        // Reuse one image ID for all previews, including after a resize.
        let random = uuid::Uuid::new_v4().as_u128() as u32;
        // In tmux, encode the low byte as a palette index and the high byte
        // as a diacritic. This survives tmux clients limited to 256 colors.
        let id = if tmux {
            (random & 0xff00_0000) | (16 + (random & 0xff) % 240)
        } else {
            random.max(1)
        };
        Self { cell, tmux, id }
    }

    pub(crate) fn prepare(self, image: DynamicImage) -> Picture {
        if self.tmux {
            let kitty = StatefulKitty::new(self.id, true, false, false);
            return Picture::Pane {
                palette: self.id as u8,
                released: false,
                image: Box::new(StatefulProtocol::new(
                    image,
                    self.cell,
                    None,
                    StatefulProtocolType::Kitty(kitty),
                )),
            };
        }
        Picture::Direct {
            width: image.width(),
            height: image.height(),
            data: STANDARD.encode(image.into_rgba8().as_raw()),
            area: Rect::default(),
        }
    }
}

pub(crate) enum Picture {
    Pane {
        palette: u8,
        image: Box<StatefulProtocol>,
        /// The terminal dropped the pixels while the preview stayed open:
        /// the protocol still counts them as sent.
        released: bool,
    },
    Direct {
        width: u32,
        height: u32,
        data: String,
        area: Rect,
    },
}

impl Picture {
    pub(crate) fn render(&mut self, frame: &mut Frame<'_>, area: Rect) -> Result<(), String> {
        match self {
            Self::Direct {
                area: placement, ..
            } => *placement = area,
            Self::Pane {
                image,
                palette,
                released,
            } => {
                if std::mem::take(released) {
                    // Encoding again is the protocol's only way to forget
                    // that it transmitted: the next render sends them anew.
                    let resize = Resize::default();
                    let size = image.size_for(resize.clone(), area.into());
                    image.resize_encode(&resize, size);
                }
                frame.render_stateful_widget(
                    ratatui_image::StatefulImage::default(),
                    area,
                    image.as_mut(),
                );
                if let Some(Err(error)) = image.last_encoding_result() {
                    return Err(error.to_string());
                }
                // The placeholder's foreground encodes an ID, even when text
                // colors are disabled. Restore the text color after each cell
                // because the next diff can start in the middle of a row.
                let monochrome = crossterm::style::Colored::ansi_color_disabled_memoized();
                let buf = frame.buffer_mut();
                for pos in area.positions() {
                    let cell = &mut buf[pos];
                    if cell.fg == Color::Rgb(0, 0, *palette) {
                        cell.set_fg(Color::Indexed(*palette));
                        if monochrome {
                            let symbol = format!("\x1b[38;5;{palette}m{}\x1b[39m", cell.symbol());
                            cell.set_symbol(&symbol);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The terminal released this open preview's pixels (its pane lost the
    /// focus): when shown again it transmits them again.
    pub(crate) fn pixels_released(&mut self) {
        if let Self::Pane { released, .. } = self {
            *released = true;
        }
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Decoded image preview")
    }
}

/// Place a direct image after Ratatui flushes its text. Keep its pixels in
/// the terminal on resize, and release them when the viewer closes.
#[derive(Default)]
pub(crate) struct Display {
    shown: Option<(u64, Rect)>,
    pane_visible: bool,
}

impl Display {
    /// True when it released the pixels of placeholder previews: one kept
    /// open (in the pane that lost the focus) must be told, so it transmits
    /// them again when shown.
    pub(crate) fn sync(
        &mut self,
        out: &mut impl Write,
        graphics: Graphics,
        target: Option<(u64, &Picture)>,
    ) -> io::Result<bool> {
        let id = graphics.id;
        if graphics.tmux {
            // Ratatui erases the placeholder cells. Also release the backing
            // pixels in the outer terminal, including when this process exits.
            let visible = matches!(target, Some((_, Picture::Pane { .. })));
            let released = self.pane_visible && !visible;
            if released {
                write!(
                    out,
                    "\x1bPtmux;\x1b\x1b_Ga=d,d=I,i={id},q=2\x1b\x1b\\\x1b\\"
                )?;
                out.flush()?;
            }
            self.pane_visible = visible;
            return Ok(released);
        }
        let Some((
            ticket,
            Picture::Direct {
                width,
                height,
                data,
                area,
            },
        )) = target
            .filter(|(_, image)| matches!(image, Picture::Direct { area, .. } if !area.is_empty()))
        else {
            if self.shown.take().is_some() {
                write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\")?;
                out.flush()?;
            }
            return Ok(false);
        };
        if self.shown == Some((ticket, *area)) {
            return Ok(false);
        }
        let moved = self.shown.is_some_and(|(previous, _)| previous == ticket);
        if self.shown.is_some() {
            let delete = if moved { 'i' } else { 'I' };
            write!(out, "\x1b_Ga=d,d={delete},i={id},q=2\x1b\\")?;
        }
        if !moved {
            let mut chunks = data.as_bytes().chunks(4096).peekable();
            write!(out, "\x1b_Ga=t,f=32,s={width},v={height},i={id},q=2,")?;
            while let Some(chunk) = chunks.next() {
                let more = u8::from(chunks.peek().is_some());
                write!(out, "m={more};")?;
                out.write_all(chunk)?;
                out.write_all(b"\x1b\\")?;
                if more != 0 {
                    out.write_all(b"\x1b_Gq=2,")?;
                }
            }
        }
        let (cols, rows) = cells(*width, *height, graphics.cell, *area);
        // DECSC/DECRC preserve the editor's real cursor; C=1 suppresses
        // the graphics protocol's default cursor movement.
        write!(
            out,
            "\x1b7\x1b[{};{}H\x1b_Ga=p,i={id},c={cols},r={rows},C=1,q=2\x1b\\\x1b8",
            area.y + 1,
            area.x + 1
        )?;
        out.flush()?;
        self.shown = Some((ticket, *area));
        Ok(false)
    }
}

/// The cells a `width`×`height` image covers in `area`, scaled down to fit
/// and never up. Rounding up a scale that exactly fits one side can land a
/// cell past it, so each side is clamped to the area.
fn cells(width: u32, height: u32, cell: FontSize, area: Rect) -> (u16, u16) {
    let scale = (f64::from(area.width) * f64::from(cell.width) / f64::from(width))
        .min(f64::from(area.height) * f64::from(cell.height) / f64::from(height))
        .min(1.0);
    let cols = (f64::from(width) * scale / f64::from(cell.width)).ceil() as u16;
    let rows = (f64::from(height) * scale / f64::from(cell.height)).ceil() as u16;
    (cols.min(area.width), rows.min(area.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_whose_pixels_were_released_transmits_them_again() {
        let graphics = Graphics {
            id: 0x0100_0020,
            cell: FontSize::new(8, 16),
            tmux: true,
        };
        let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]));
        let mut picture = graphics.prepare(image.into());
        let backend = ratatui::backend::TestBackend::new(10, 4);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let mut transmits = |picture: &mut Picture| {
            let mut sent = false;
            terminal
                .draw(|frame| {
                    picture.render(frame, Rect::new(0, 0, 4, 2)).unwrap();
                    sent = frame.buffer_mut()[(0, 0)].symbol().contains("a=T");
                })
                .unwrap();
            sent
        };
        let first = transmits(&mut picture);
        let again = transmits(&mut picture);
        let mut display = Display::default();
        let mut wire = Vec::new();
        display
            .sync(&mut wire, graphics, Some((1, &picture)))
            .unwrap();
        // The focused pane changes; the preview stays open in the other one.
        let released = display.sync(&mut wire, graphics, None).unwrap();
        picture.pixels_released();
        let shown_again = transmits(&mut picture);
        assert_eq!(
            (first, again, released, shown_again),
            (true, false, true, true)
        );
    }

    #[test]
    fn a_placement_never_spills_past_its_area() {
        let area = Rect::new(0, 0, 98, 24);
        assert_eq!(cells(1035, 100, FontSize::new(8, 16), area), (98, 5));
    }

    #[test]
    fn direct_placement_reuses_pixels_on_resize_and_releases_them_on_close() {
        let graphics = Graphics {
            id: 7,
            cell: FontSize::new(8, 16),
            tmux: false,
        };
        let mut pixel_data = vec![0u8; 64 * 32 * 4];
        pixel_data[0..4].copy_from_slice(&[6, 17, 44, 255]);
        let image = image::RgbaImage::from_raw(64, 32, pixel_data.clone()).unwrap();
        let mut picture = graphics.prepare(image.into());
        let Picture::Direct { area, .. } = &mut picture else {
            panic!("expected cursor placement")
        };
        *area = Rect::new(4, 3, 20, 5);
        let mut display = Display::default();
        let mut wire = Vec::new();
        display
            .sync(&mut wire, graphics, Some((3, &picture)))
            .unwrap();
        let text = std::str::from_utf8(&wire).unwrap();
        let payload: String = text
            .split("\x1b_G")
            .filter_map(|packet| {
                packet
                    .split_once(';')?
                    .1
                    .split_once("\x1b\\")
                    .map(|(chunk, _)| chunk)
            })
            .collect();
        assert_eq!(STANDARD.decode(payload).unwrap(), pixel_data);
        assert!(text.contains("\x1b[4;5H\x1b_Ga=p,i=7,c=8,r=2,"));
        wire.clear();
        display
            .sync(&mut wire, graphics, Some((3, &picture)))
            .unwrap();
        assert!(wire.is_empty());
        let Picture::Direct { area, .. } = &mut picture else {
            unreachable!()
        };
        area.width = 4;
        display
            .sync(&mut wire, graphics, Some((3, &picture)))
            .unwrap();
        let text = std::str::from_utf8(&wire).unwrap();
        assert!(text.contains("a=d,d=i,i=7"));
        assert!(text.contains("c=4,r=1"));
        assert!(!text.contains("a=t"));
        wire.clear();
        display.sync(&mut wire, graphics, None).unwrap();
        assert_eq!(wire, b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }
}
