use sea_orm_paradedb::ParadeDbIndex;

#[derive(ParadeDbIndex)]
#[paradedb_index(name = "idx", table = "items")]
struct BadLiteralAndTokenizer {
    #[paradedb(key)]
    id: i32,
    #[paradedb(literal, tokenizer = "simple")]
    title: String,
}

fn main() {}
