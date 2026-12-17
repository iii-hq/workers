// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The private one-shot manager (`__folder-host`): a trusted supervisor
//! starts one sealed run on private inherited sockets. Not worker API. A
//! run's host folders are plain host paths in its start request; the folder
//! proxy (`sealed_start::proxy`) serves them.

pub(crate) mod service;
