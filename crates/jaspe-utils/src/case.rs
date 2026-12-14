pub fn words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = input.chars().collect();
    for (index, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        let boundary = c.is_uppercase()
            && !current.is_empty()
            && (current
                .chars()
                .last()
                .is_some_and(|p| p.is_lowercase() || p.is_ascii_digit())
                || chars.get(index + 1).is_some_and(|n| {
                    n.is_lowercase() && current.chars().last().is_some_and(char::is_uppercase)
                }));
        if boundary {
            words.push(std::mem::take(&mut current));
        }
        current.push(c);
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

pub fn to_kebab_case(input: &str) -> String {
    join_lower(input, "-")
}

pub fn to_snake_case(input: &str) -> String {
    join_lower(input, "_")
}

pub fn to_screaming_snake_case(input: &str) -> String {
    to_snake_case(input).to_uppercase()
}

pub fn to_pascal_case(input: &str) -> String {
    words(input).iter().map(|w| capitalize(w)).collect()
}

pub fn to_camel_case(input: &str) -> String {
    let pascal = to_pascal_case(input);
    let mut chars = pascal.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn to_title_case(input: &str) -> String {
    words(input)
        .iter()
        .map(|w| capitalize(w))
        .collect::<Vec<_>>()
        .join(" ")
}

fn join_lower(input: &str, separator: &str) -> String {
    words(input)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join(separator)
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first
            .to_uppercase()
            .chain(chars.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_cases() {
        assert_eq!(to_kebab_case("My Cool_App"), "my-cool-app");
        assert_eq!(to_snake_case("myCoolApp"), "my_cool_app");
        assert_eq!(to_pascal_case("my-cool-app"), "MyCoolApp");
        assert_eq!(to_camel_case("my-cool-app"), "myCoolApp");
        assert_eq!(to_title_case("my-cool-app"), "My Cool App");
        assert_eq!(to_screaming_snake_case("my-app"), "MY_APP");
        assert_eq!(to_kebab_case("HTTPServer"), "http-server");
        assert_eq!(to_snake_case("app2Go"), "app2_go");
    }
}
