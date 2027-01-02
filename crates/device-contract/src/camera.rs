use crate::{MAX_PHOTO_BASE64, Upload, sized};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Facing {
    Back,
    Front,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cameras {
    /// In the order the person set on the device.
    pub cameras: Vec<CameraInfo>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraInfo {
    pub id: CameraId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<Facing>,
    /// False also for a built-in camera under a closed lid.
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraId(
    #[serde(deserialize_with = "camera_id")]
    #[schemars(length(min = 1))]
    pub String,
);

fn camera_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let id = String::deserialize(deserializer)?;
    if id.is_empty() {
        return Err(D::Error::custom("give a camera id"));
    }
    Ok(id)
}

/// An id, `front`, `back` or a list of them. Try in order, skipping cameras
/// that are disconnected, fail or give an all-black picture. At most one
/// picture leaves the device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Camera {
    One(CameraId),
    Several(
        #[serde(deserialize_with = "choices")]
        #[schemars(length(min = 1))]
        Vec<CameraId>,
    ),
}

fn choices<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<CameraId>, D::Error> {
    let cameras = Vec::deserialize(deserializer)?;
    if cameras.is_empty() {
        return Err(D::Error::custom("give at least one camera"));
    }
    Ok(cameras)
}

fn camera<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Camera>, D::Error> {
    Camera::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptureRequest {
    /// Left out, use the first connected camera in the order set on the
    /// device. Never substitute another camera for `front` or `back`.
    /// Without a match, try the next choice or give NOT_AVAILABLE.
    #[serde(
        default,
        deserialize_with = "camera",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Camera")]
    pub camera: Option<Camera>,
    /// Check on the device before anything leaves it. Try the next camera
    /// if nobody is there. If none fits, give NOBODY_THERE if any picture
    /// was checked and showed nobody, otherwise NOT_AVAILABLE.
    #[serde(default)]
    pub require_person: bool,
    /// PUT the original JPEG here instead of answering with an image block.
    /// Keep the camera, DateTimeOriginal and OffsetTimeOriginal in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<Upload>,
    /// Put the place in the original only when location is also on.
    #[serde(default)]
    pub include_location: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Capture {
    Picture(Photo),
    Uploaded(UploadedPhoto),
}

/// No image block and no signed link. A 412 counts as success only on a
/// retry of the same bytes in this call after the PUT's answer was lost.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UploadedPhoto {
    pub camera_id: CameraId,
    pub width: u32,
    pub height: u32,
    pub taken_at_ms: i64,
    pub size_bytes: NonZeroU64,
    /// Of the bytes sent, in lower case hexadecimal.
    #[serde(deserialize_with = "sha256")]
    #[schemars(regex(pattern = "^[0-9a-f]{64}$"))]
    pub sha256: String,
    pub has_location: bool,
}

fn sha256<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let hash = String::deserialize(deserializer)?;
    if hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        Ok(hash)
    } else {
        Err(D::Error::custom(
            "give the SHA-256 in lower case hexadecimal",
        ))
    }
}

/// A limit the person set for all callers together. Count only pictures
/// that left the device or may have left it, including a lost PUT answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CaptureDelay {
    NotAllowedYet {
        message: String,
        /// How long to wait. If absent, a person must allow the photo on
        /// the device first. Don't retry on a timer.
        #[serde(
            default,
            deserialize_with = "retry_after",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "NonZeroU64")]
        retry_after_ms: Option<NonZeroU64>,
    },
}

fn retry_after<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<NonZeroU64>, D::Error> {
    NonZeroU64::deserialize(deserializer).map(Some)
}

/// The device decides which pictures need a button press on the device.
/// Nothing left it. Don't retry or count the picture toward a limit yet.
/// Only one picture waits. Another call gets the same code without a new
/// photo. Keep the link short-lived. On approval upload only while it
/// is valid. On refusal or expiry delete the picture without sending it.
/// Without an upload address delete it at once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum CaptureWait {
    WaitsForPerson {
        /// Give no reason here. Only the device shows it.
        message: String,
    },
}

/// As `computer::screenshot` answers, so that an agent sees the picture.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Photo {
    /// One block: the photo.
    #[serde(deserialize_with = "one_block")]
    #[schemars(length(min = 1, max = 1))]
    pub content: Vec<PhotoBlock>,
    pub details: PhotoDetails,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhotoBlock {
    Image {
        mime: PhotoMime,
        /// The JPEG in base64, upright, and without where it was taken. At
        /// most 200000 characters.
        #[serde(deserialize_with = "photo_data")]
        #[schemars(length(min = 1, max = 200_000))]
        data: String,
    },
}

/// A JPEG and nothing else, so that every caller can show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum PhotoMime {
    #[serde(rename = "image/jpeg")]
    Jpeg,
}

fn one_block<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<PhotoBlock>, D::Error> {
    let content = Vec::deserialize(deserializer)?;
    match content.len() {
        1 => Ok(content),
        _ => Err(D::Error::custom("`content` has one block, the photo")),
    }
}

fn photo_data<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    sized(
        "data",
        String::deserialize(deserializer)?,
        1,
        MAX_PHOTO_BASE64,
    )
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PhotoDetails {
    pub camera_id: CameraId,
    /// In pixels, as sent.
    pub width: u32,
    pub height: u32,
    /// When it was taken, in Unix milliseconds.
    pub taken_at_ms: i64,
}
