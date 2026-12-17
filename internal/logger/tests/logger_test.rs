//! Port of esbuild's "internal/logger/logger_test.go".

use std::collections::HashMap;

use esbuild_logger as logger;

#[test]
fn test_msg_ids() {
    for id in logger::MSG_ID_NONE.0..=logger::MSG_ID_END.0 {
        let str = logger::msg_id_to_string(logger::MsgID(id));
        if str.is_empty() {
            continue;
        }

        let mut overrides: HashMap<logger::MsgID, logger::LogLevel> = HashMap::new();
        logger::string_to_msg_ids(str, logger::LogLevel::LevelError, &mut overrides);
        assert!(!overrides.is_empty(), "Failed to find message id(s) for the string {str:?}");

        for (k, v) in overrides {
            assert_eq!(logger::msg_id_to_string(k), str);
            assert_eq!(v, logger::LogLevel::LevelError);
        }
    }
}
