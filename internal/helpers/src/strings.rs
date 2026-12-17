use go_std::strconv;

pub fn string_arrays_equal(a: &[String], b: &[String]) -> bool {
    a == b
}

pub fn string_array_arrays_equal(a: &[Vec<String>], b: &[Vec<String>]) -> bool {
    a == b
}

pub fn string_array_to_quoted_comma_separated_string(a: &[String]) -> String {
    let mut sb = String::new();
    for (i, str) in a.iter().enumerate() {
        if i > 0 {
            sb.push_str(", ");
        }
        sb.push_str(&strconv::quote_str(str));
    }
    sb
}
