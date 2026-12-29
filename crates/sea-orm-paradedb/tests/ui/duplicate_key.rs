use sea_orm_paradedb::ParadeDbIndex;

#[derive(ParadeDbIndex)]
#[paradedb_index(name = "idx", table = "items")]
struct BadDupKey {
    #[paradedb(key)]
    id: i32,
    #[paradedb(key)]
    id2: i32,
}

fn main() {}
