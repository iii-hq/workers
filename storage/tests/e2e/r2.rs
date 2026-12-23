//! Real R2 checks. Gated on R2_ACCOUNT_ID + R2_ACCESS_KEY_ID + R2_SECRET_ACCESS_KEY + R2_TEST_BUCKET.

use std::collections::HashMap;
use std::sync::Arc;
use storage::backend::{Backend, GetReq, PutReq, factory};
use storage::config::{BucketConfig, ProvidersConfig, R2BucketConfig};

/// The bucket the R2 variables name; `None` when one is unset.
async fn backend() -> Option<Arc<dyn Backend>> {
    let (Ok(account), Ok(ak), Ok(sk), Ok(bucket)) = (
        std::env::var("R2_ACCOUNT_ID"),
        std::env::var("R2_ACCESS_KEY_ID"),
        std::env::var("R2_SECRET_ACCESS_KEY"),
        std::env::var("R2_TEST_BUCKET"),
    ) else {
        eprintln!("e2e:r2 — skip: R2 env vars not all set");
        return None;
    };
    let cfg = BucketConfig::R2(R2BucketConfig {
        bucket: Some(bucket),
        account_id: account,
        access_key_id: ak,
        secret_access_key: sk,
        endpoint_url: None,
        notifications: None,
        display: None,
        read_only: false,
    });
    let material = storage::material::Material::literal(&cfg).expect("literal credentials");
    Some(
        factory::build(
            "e2e",
            &cfg,
            &ProvidersConfig::default(),
            None,
            None,
            &material,
            factory::Purpose::Live,
        )
        .await
        .expect("backend build"),
    )
}

#[tokio::test]
#[ignore = "opt-in: set R2_ACCOUNT_ID, R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY, R2_TEST_BUCKET"]
async fn r2_round_trip() {
    let Some(backend) = backend().await else {
        return;
    };
    let key = format!(
        "e2e/storage/{}.bin",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    );
    let body = b"hello-r2".to_vec();
    backend
        .put(PutReq {
            key: key.clone(),
            body: body.clone(),
            content_type: "application/octet-stream".into(),
            cache_control: None,
            metadata: HashMap::new(),
            if_none_match: false,
        })
        .await
        .expect("put");
    let got = backend
        .read_object(GetReq {
            key: key.clone(),
            ..Default::default()
        })
        .await
        .expect("get");
    assert_eq!(got.body, body);
    backend
        .delete(storage::backend::DeleteReq {
            key,
            version_id: None,
        })
        .await
        .expect("delete");
}

/// Signs part `number` of the upload for `data`, then sends `sent` to it.
async fn put_part(
    state: &storage::handlers::AppState,
    key: &str,
    upload_id: &str,
    number: u32,
    data: &[u8],
    sent: &[u8],
    with_signed_headers: bool,
) -> reqwest::Response {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use sha2::{Digest, Sha256};
    let signed = storage::handlers::multipart::presign(
        state,
        storage::handlers::multipart::PresignReq {
            bucket: "e2e".into(),
            key: key.into(),
            upload_id: upload_id.into(),
            part_number: number,
            size: data.len() as u64,
            checksum_sha256: STANDARD.encode(Sha256::digest(data)),
            expires_in_seconds: 60,
        },
    )
    .await
    .expect("presign part");
    let mut request = reqwest::Client::new().put(&signed.url).body(sent.to_vec());
    if with_signed_headers {
        for (name, value) in &signed.headers {
            request = request.header(name, value);
        }
    }
    request
        .send()
        .await
        .unwrap_or_else(|_| panic!("signed upload request failed"))
}

/// The multipart controls against the real provider: a part URL takes only
/// the bytes it was signed for, and the object's ETag is the MD5 of the
/// parts' MD5s. Leaves nothing behind in the bucket.
#[tokio::test]
#[ignore = "opt-in: set R2_ACCOUNT_ID, R2_ACCESS_KEY_ID, R2_SECRET_ACCESS_KEY, R2_TEST_BUCKET"]
async fn r2_multipart_contract() {
    use futures_util::FutureExt;
    use storage::handlers::{AppState, head_object, multipart};
    let Some(backend) = backend().await else {
        return;
    };
    let state = AppState::new(HashMap::from([("e2e".to_string(), backend.clone())]));
    let key = format!(
        "qa/multipart/{}/double",
        hex::encode(rand::random::<[u8; 16]>())
    );
    let identity = |upload_id: &str| multipart::Identity {
        bucket: "e2e".into(),
        key: key.clone(),
        upload_id: upload_id.into(),
    };
    let create = || async {
        multipart::create(
            &state,
            multipart::CreateReq {
                bucket: "e2e".into(),
                key: key.clone(),
                content_type: "video/mp4".into(),
                metadata: HashMap::from([("token".into(), "example".into())]),
            },
        )
        .await
        .expect("create multipart")
        .upload_id
    };
    let complete = |upload_id: &str, parts: Vec<multipart::Part>| {
        multipart::complete(
            &state,
            multipart::CompleteReq {
                bucket: "e2e".into(),
                key: key.clone(),
                upload_id: upload_id.into(),
                parts,
                if_none_match: None,
            },
        )
    };
    let part = |number: u32, size: usize, etag: &str| multipart::Part {
        part_number: number,
        size: size as u64,
        etag: etag.into(),
        // Shape only: R2 keeps no SHA-256 to compare it with.
        checksum_sha256: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
    };
    // R2 takes parts under 5 MiB only in the last position.
    let first = vec![0x5a; 5 * 1024 * 1024];
    let second = [0x7a];
    // MD5 of each part, and of the two digests together.
    let etags = [
        "\"25d2d1999157e62fe9ff79ff9de06274\"",
        "\"fbade9e36a3f36d3d676c1b808451dd7\"",
    ];
    let object_etag = "\"3dde21c80975aaed27b925d56a2323c4-2\"";

    let uploads = std::sync::Mutex::new(Vec::<String>::new());
    let result = std::panic::AssertUnwindSafe(async {
        let capabilities = multipart::capabilities(
            &state,
            multipart::CapabilitiesReq {
                bucket: "e2e".into(),
            },
        )
        .await
        .expect("capabilities");
        assert_eq!(capabilities.contract, Some(multipart::R2_CONTRACT));

        let id = create().await;
        uploads.lock().unwrap().push(id.clone());
        let other = put_part(&state, &key, &id, 2, &second, &[0x7b], true).await;
        assert_eq!(
            other.status(),
            400,
            "the URL took bytes it was not signed for"
        );
        let unbound = put_part(&state, &key, &id, 2, &second, &second, false).await;
        assert_eq!(
            unbound.status(),
            403,
            "the URL worked without the signed hash"
        );
        for (number, data) in [(1, &first[..]), (2, &second[..])] {
            let response = put_part(&state, &key, &id, number, data, data, true).await;
            assert!(
                response.status().is_success(),
                "part {number}: {}",
                response.status()
            );
            assert_eq!(
                response.headers().get("etag").unwrap().to_str().unwrap(),
                etags[number as usize - 1]
            );
        }
        let listed = multipart::list(&state, identity(&id))
            .await
            .expect("list parts");
        assert_eq!(
            serde_json::to_value(&listed.parts).unwrap(),
            serde_json::json!([
                { "part_number": 1, "size": first.len(), "etag": etags[0] },
                { "part_number": 2, "size": 1, "etag": etags[1] },
            ])
        );
        let swapped = vec![part(1, first.len(), etags[1]), part(2, 1, etags[1])];
        let error = complete(&id, swapped).await.unwrap_err();
        assert!(
            error.contains("InvalidPart"),
            "unexpected completion error: {error}"
        );
        let manifest = vec![part(1, first.len(), etags[0]), part(2, 1, etags[1])];
        let completed = complete(&id, manifest).await.expect("complete");
        assert_eq!(
            serde_json::to_value(&completed).unwrap(),
            serde_json::json!({ "etag": object_etag })
        );
        let head = head_object::handle_head(
            &state,
            head_object::HeadReq {
                bucket: "e2e".into(),
                key: key.clone(),
                version_id: None,
                checksum_mode: true,
            },
        )
        .await
        .expect("head");
        assert_eq!(head.etag, object_etag);
        assert_eq!(head.size, first.len() as u64 + 1);
        assert_eq!(head.content_type, "video/mp4");
        assert_eq!(head.metadata.unwrap().get("token").unwrap(), "example");
        assert_eq!(head.checksum_sha256, None);

        // The key is taken: a second upload must not replace the object.
        let late = create().await;
        uploads.lock().unwrap().push(late.clone());
        let response = put_part(&state, &key, &late, 1, &second, &second, true).await;
        assert!(response.status().is_success());
        let error = complete(&late, vec![part(1, 1, etags[1])])
            .await
            .unwrap_err();
        assert!(
            error.contains("PreconditionFailed"),
            "unexpected completion error: {error}"
        );
        for _ in 0..2 {
            assert!(
                multipart::abort(&state, identity(&late))
                    .await
                    .unwrap()
                    .aborted
            );
        }
        let error = multipart::list(&state, identity(&late)).await.unwrap_err();
        assert!(
            error.contains("NoSuchUpload"),
            "unexpected list error: {error}"
        );
    })
    .catch_unwind()
    .await;
    let mut cleaned = true;
    let opened = uploads.lock().unwrap().clone();
    for id in &opened {
        cleaned &= multipart::abort(&state, identity(id)).await.is_ok();
    }
    cleaned &= backend
        .delete(storage::backend::DeleteReq {
            key: key.clone(),
            version_id: None,
        })
        .await
        .is_ok();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
    assert!(cleaned, "failed to clean up test uploads or objects");
}
