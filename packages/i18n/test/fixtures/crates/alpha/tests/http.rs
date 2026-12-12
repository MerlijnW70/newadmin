const STALE: &str = "stale_constant";

impl Reply {
    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.body["error"]["code"], code);
    }
}

async fn check(reply: Reply) {
    reply.fails(422, "fails_second_argument");
    reply.fails(
        409,
        "fails_multiline",
    );
    reply.fails(409, STALE);
    let error = json!({ "error": { "code": "error_object_code", "request_id": "rid-1" } });
    let fields = json!([{ "field": "email", "code": "field_error_code" }]);
    let top = json!({ "code": "message_body_code", "message": "Nope" });
    let request = json!({ "code": "123456" });
    let login = json!({ "current_password": "secret", "code": "000000" });
    let nested = json!({ "data": { "code": "nested_not_error" } });
    let listed = json!(["code", "list_not_object"]);
    let constant = json!({ "field": "email", "code": STALE });
    let flag = reply.fails;
}

fn odd() {
    call("code": "paren_not_object");
}

"code": "outside_any_object"
