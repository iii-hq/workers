#![allow(dead_code)]

pub mod chance;
pub mod device;
pub mod live;
pub mod store;
pub mod worker;

use std::sync::Arc;

use cockpit::dashboard::boot::{Wakes, register_internal};
use cockpit::dashboard::bus::EngineBus;
use cockpit::dashboard::functions::{Home, register};
use cockpit::dashboard::served::Names;

/// Every function that the Dashboard brings, under both of its ids.
pub async fn every_function() -> iii_function_titles::Functions {
    iii_function_titles::registered(async |iii| {
        let home = Home::new(Arc::new(EngineBus::new(iii.clone())));
        let mut functions = register(&iii, &home, Names::Now);
        functions.extend(register(&iii, &home, Names::Before));
        functions.extend(register_internal(&iii, &home, &Wakes::default()));
        functions.extend(cockpit::open::register(&iii, &home));
        functions.extend(cockpit::sidebar::register(&iii, &home));
        functions
    })
    .await
}
