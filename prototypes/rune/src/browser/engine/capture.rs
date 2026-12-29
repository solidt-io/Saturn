//! Element inspection never injects a page-visible bridge. The entire
//! viewport only leaves this worker to enter local review. A single pick is
//! cropped before handoff. No clipboard access without a direct copy gesture.
use super::*;

const INSPECT: &str = include_str!("inspect.js");

impl Page {
    pub(super) fn evaluate(&mut self, params: Value) -> Result<Value> {
        let world = self.wire.call(
            "Page.createIsolatedWorld",
            json!({"frameId":self.frame,"worldName":"Saturn element inspector"}),
        )?;
        let expression = if params["action"] == "title" {
            "document.title.slice(0,180)".to_owned()
        } else {
            format!("({INSPECT})({})", serde_json::to_string(&params)?)
        };
        let value = self.wire.call(
            "Runtime.evaluate",
            json!({
                "expression":expression,"contextId":world["executionContextId"],
                "returnByValue":true,"timeout":1500,"silent":true
            }),
        )?;
        if let Some(exception) = value.get("exceptionDetails") {
            let reason = exception["exception"]["description"]
                .as_str()
                .unwrap_or("Choose a visible element");
            bail!("{}", reason.lines().next().unwrap_or("Selection failed"));
        }
        Ok(value["result"]["value"].clone())
    }

    fn selected(&mut self, selection: Selection, point: Option<[f32; 2]>) -> Result<Vec<Pick>> {
        ensure!(
            selection.epoch == self.nav.epoch && !self.nav.loading,
            "The page changed. Select again."
        );
        let action = match (selection.mode, point) {
            (Mode::Inspect | Mode::Single, _) => "inspect",
            (Mode::Multiple, Some(_)) => "pick",
            (Mode::Multiple, None) => "review",
            (Mode::Screenshot, _) => return Ok(vec![]),
        };
        let v = self.evaluate(json!({"action":action,"point":point,"id":selection.serial}))?;
        let picks: Vec<Pick> = if action == "inspect" {
            vec![serde_json::from_value(v)?]
        } else {
            serde_json::from_value(v)?
        };
        ensure!(
            picks.len() <= 12
                && picks.iter().all(|p| p.rect.iter().all(|n| n.is_finite())
                    && p.rect[2] > 0.
                    && p.rect[3] > 0.
                    && p.rect[0] < 1.
                    && p.rect[1] < 1.
                    && p.rect[0] + p.rect[2] > 0.
                    && p.rect[1] + p.rect[3] > 0.),
            "An element is no longer visible. Select it again."
        );
        Ok(picks)
    }

    pub(super) fn pick(&mut self, selection: Selection, point: [f32; 2]) -> Result<()> {
        let picks = self.selected(selection, Some(point))?;
        if selection.mode == Mode::Single {
            self.screenshot(selection, picks)?;
        } else {
            self.out.emit(Event::Picked(selection, picks));
        }
        Ok(())
    }

    pub(super) fn capture(&mut self, selection: Selection) -> Result<()> {
        let picks = self.selected(selection, None)?;
        self.screenshot(selection, picks)
    }

    fn screenshot(&mut self, selection: Selection, picks: Vec<Pick>) -> Result<()> {
        let response = self.wire.call(
            "Page.captureScreenshot",
            json!({"format":"png","fromSurface":true,"captureBeyondViewport":false}),
        )?;
        ensure!(
            !self.wire.moved(),
            "The page changed during capture. Select again."
        );
        let image = crate::markup::decode(&response, image::ImageFormat::Png)
            .map_err(anyhow::Error::msg)?;
        let image = if selection.mode == Mode::Single {
            let [x, y, w, h] = picks[0].rect;
            let (width, height) = image.dimensions();
            let x0 = (x.max(0.) * width as f32).floor() as u32;
            let y0 = (y.max(0.) * height as f32).floor() as u32;
            let x1 = ((x + w).min(1.) * width as f32).ceil() as u32;
            let y1 = ((y + h).min(1.) * height as f32).ceil() as u32;
            ensure!(x1 > x0 && y1 > y0, "Choose a visible element");
            image::imageops::crop_imm(&image, x0, y0, x1 - x0, y1 - y0).to_image()
        } else {
            image
        };
        self.out.emit(Event::Captured(selection, picks, image));
        Ok(())
    }
}
