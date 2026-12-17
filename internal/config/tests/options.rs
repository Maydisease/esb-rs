use std::sync::{Arc, Mutex};

use esbuild_config::*;

#[test]
fn shared_options() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Options<'_>>();
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let cache = Mutex::new((MangleCache::new(), std::collections::HashMap::new()));
    let options = Options {
        injected_defines: vec![InjectedDefine {
            data: js_ast::E::EString(
                alloc.new_box(js_ast::EString { value: alloc.slice(&[0xd800, 0xffff]), ..Default::default() }),
            ),
            name: "flag".into(),
            source: Default::default(),
        }],
        exclusive_mangle_cache_update: Some(Arc::new(move |callback| {
            let mut lock = cache.lock().unwrap();
            let (props, css) = &mut *lock;
            callback(Some(props), css)
        })),
        ..Default::default()
    };
    std::thread::scope(|s| {
        s.spawn(|| {
            let options = &options;
            let js_ast::E::EString(e) = &options.injected_defines[0].data else { panic!() };
            assert_eq!(e.value, &[0xd800, 0xffff]);
            options.exclusive_mangle_cache_update.as_ref().unwrap()(&mut |props, css| {
                props.unwrap().insert("reserved".into(), None);
                css.insert("used".into(), true);
            });
        });
    });
    let mut called = false;
    options.exclusive_mangle_cache_update.unwrap()(&mut |props, css| {
        called = true;
        assert_eq!(props.unwrap()[&b"reserved"[..]], None);
        assert!(css[&b"used"[..]]);
    });
    assert!(called);
}
