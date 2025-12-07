use strum::EnumString;

#[derive(Debug, PartialEq, EnumString)]
pub enum SortBy {
    #[strum(ascii_case_insensitive, serialize = "name", serialize = "n")]
    Name,
    #[strum(ascii_case_insensitive, serialize = "size", serialize = "s")]
    Size,
}

#[derive(Debug, PartialEq, EnumString)]
pub enum SortOrder {
    #[strum(ascii_case_insensitive, serialize = "ascending", serialize = "asc")]
    Ascending,
    #[strum(ascii_case_insensitive, serialize = "descending", serialize = "desc")]
    Descending,
}
