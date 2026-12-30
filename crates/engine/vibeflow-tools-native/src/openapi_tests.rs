//! Reading of OpenAPI files and requests prepared for their operations.

use crate::openapi::{Document, Operation, Toolkit};
use base64::Engine;
use serde_json::{Map, Value, json};

const EVENTS: &str = r##"
openapi: 3.0.3
info: {title: Events, version: "1"}
servers:
  - url: https://{region}.example.com/v1/
    description: Main
    variables: {region: {default: eu}}
  - url: /relative
paths:
  /events:
    get:
      operationId: listEvents
      summary: List the events
      parameters:
        - {name: city, in: query, required: true, schema: {type: string}, description: Town}
        - {name: tags, in: query, schema: {type: array, items: {type: string}}}
        - {name: ids, in: query, explode: false, schema: {type: array, items: {type: integer}}}
        - {name: page, in: query, style: deepObject, explode: true, schema: {type: object, properties: {size: {type: integer}}}}
        - {name: filter, in: query, content: {application/json: {schema: {type: object}}}}
        - {name: X-Trace, in: header, schema: {type: string}}
        - {name: Authorization, in: header, schema: {type: string}}
      responses:
        200: {description: ok}
    post:
      operationId: createEvent
      requestBody: {$ref: '#/components/requestBodies/Event'}
      responses: {201: {description: created}}
  /events/{id}:
    parameters:
      - $ref: '#/components/parameters/Id'
    delete:
      description: Delete an event
      responses: {204: {description: done}}
    options: {responses: {200: {description: ignored}}}
  /files/{folder}/{name}:
    put:
      operationId: upload
      requestBody: {content: {multipart/form-data: {schema: {type: object, properties: {note: {type: string}}}}}}
  /login:
    post:
      operationId: login
      requestBody: {required: true, content: {application/x-www-form-urlencoded: {schema: {type: object, properties: {user: {type: string}}}}}}
  /note:
    patch:
      operationId: note
      requestBody: {required: true, content: {text/plain: {schema: {type: string}}}}
components:
  parameters:
    Id: {name: id, in: path, required: true, schema: {type: string, format: uuid}, description: The event}
  requestBodies:
    Event: {required: true, content: {application/json: {schema: {$ref: '#/components/schemas/Event'}}}}
  schemas:
    Base: {type: object, required: [id, name], properties: {id: {type: string, readOnly: true}, name: {type: string}}}
    Event:
      allOf:
        - $ref: '#/components/schemas/Base'
        - type: object
          required: [date]
          properties:
            date: {type: [string, 'null'], format: date-time}
            kind: {enum: [open, closed, null]}
            next: {$ref: '#/components/schemas/Event'}
            place: {oneOf: [{type: string}, {type: object, properties: {lat: {type: number, minimum: -90}}}]}
"##;

fn map(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn file(text: &str) -> String {
    let b = base64::engine::general_purpose::STANDARD.encode(text);
    json!([format!(
        "data:application/yaml;base64,{b},filename:events.yaml"
    )])
    .to_string()
}

async fn kit(more: Value) -> Result<Toolkit, String> {
    let mut c = map(json!({"inputType": "file", "openApiFile": file(EVENTS)}));
    c.extend(map(more));
    Toolkit::new(&c).await
}

fn op<'a>(k: &'a Toolkit, name: &str) -> &'a Operation {
    k.operations.iter().find(|o| o.name == name).unwrap()
}

#[tokio::test]
async fn operations_and_their_arguments() {
    let d = Document::parse(EVENTS, Some("https://docs.example.com/api/openapi.yaml")).unwrap();
    let servers: Vec<&str> = d.servers.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(
        servers,
        [
            "https://eu.example.com/v1/",
            "https://docs.example.com/relative"
        ]
    );
    let names: Vec<String> = d.list().into_iter().map(|o| o.name).collect();
    assert_eq!(
        names,
        [
            "listEvents",
            "createEvent",
            "delete_events_id",
            "upload",
            "login",
            "note"
        ]
    );
    assert_eq!(d.list()[0].description, "GET /events - List the events");

    let k = kit(json!({})).await.unwrap();
    let list = &op(&k, "listEvents").schema;
    let query = &list["properties"]["QueryParameters"];
    assert_eq!(
        query["properties"]["city"],
        json!({"type": "string", "description": "Town"})
    );
    assert_eq!(query["required"], json!(["city"]));
    assert_eq!(list["required"], json!(["QueryParameters"]));
    // The author alone decides of the authentication.
    let headers = &list["properties"]["HeaderParameters"]["properties"];
    assert_eq!(headers, &json!({"X-Trace": {"type": "string"}}));

    // Parameters of the path item, without `operationId`.
    let delete = op(&k, "delete_events_id");
    assert_eq!(delete.description, "Delete an event");
    assert_eq!(
        delete.schema["properties"]["PathParameters"]["properties"]["id"],
        json!({"type": "string", "description": "The event", "format": "uuid"})
    );
    let body = &op(&k, "createEvent").schema["properties"]["RequestBody"];
    assert_eq!(body["required"], json!(["name", "date"]), "{body}");
    let fields = &body["properties"];
    assert!(fields.get("id").is_none(), "{fields}");
    assert_eq!(
        fields["date"],
        json!({"type": "string", "format": "date-time"})
    );
    assert_eq!(fields["kind"]["enum"], json!(["open", "closed"]));
    // A type that contains itself is described once.
    assert_eq!(fields["next"], json!({"type": "object"}));
    assert_eq!(
        fields["place"]["anyOf"][1]["properties"]["lat"],
        json!({"type": "number", "minimum": -90})
    );
}

#[tokio::test]
async fn requests() {
    let k = kit(json!({"headers": "{\"Authorization\": \"Bearer s\", \"x-trace\": \"mine\"}", "removeNulls": true}))
        .await
        .unwrap();
    let run = |name: &str, args: Value| {
        k.prepared(op(&k, name), &args)
            .map(|(args, url, options)| json!({"$url": url, "$options": options, "args": args}))
    };
    let v = run("listEvents", json!({"QueryParameters": {"city": "Saint-Étienne & co", "tags": ["a", "b c"], "ids": [1, 2], "page": {"size": 5}, "filter": {"x": 1}},
        "HeaderParameters": {"X-Trace": "model"}})).unwrap();
    assert_eq!(
        v["$url"],
        "https://eu.example.com/v1/events?city=Saint-%C3%89tienne%20%26%20co&tags=a&tags=b%20c&ids=1,2&page%5Bsize%5D=5&filter=%7B%22x%22%3A1%7D"
    );
    assert_eq!(
        v["$options"],
        json!({"method": "GET", "headers": {"Authorization": "Bearer s", "x-trace": "mine"}})
    );
    assert_eq!(v["args"]["PathParameters"], json!({}));

    // An object written as a text, and values without content.
    let v = run(
        "createEvent",
        json!({"RequestBody": "{\"name\": \"Fair\", \"kind\": null, \"place\": {\"lat\": null}}"}),
    )
    .unwrap();
    assert_eq!(v["$options"]["body"], "{\"name\":\"Fair\"}");
    assert_eq!(v["$options"]["headers"]["Content-Type"], "application/json");
    assert_eq!(v["args"]["RequestBody"], json!({"name": "Fair"}));

    let v = run("login", json!({"RequestBody": {"user": "a&b"}})).unwrap();
    assert_eq!(v["$options"]["body"], "user=a%26b");
    let v = run("note", json!({"RequestBody": "{not json"})).unwrap();
    assert_eq!(v["$options"]["body"], "{not json");
    let v = run(
        "upload",
        json!({"PathParameters": {"folder": "a/b", "name": 7}, "RequestBody": {"note": "hi"}}),
    )
    .unwrap();
    assert_eq!(v["$url"], "https://eu.example.com/v1/files/a%2Fb/7");
    let body = v["$options"]["body"].as_str().unwrap();
    assert!(body.contains("name=\"note\"\r\n\r\nhi\r\n--"), "{body}");

    // A value cannot lead to another address.
    for bad in ["..", ".", ""] {
        let r = run("delete_events_id", json!({"PathParameters": {"id": bad}}));
        assert!(r.is_err(), "{bad}");
    }
    let e = run("createEvent", json!({"RequestBody": "{\"name\": oops}"})).unwrap_err();
    assert_eq!(e, "RequestBody must be a JSON object");
    let e = run("listEvents", json!({})).unwrap_err();
    assert_eq!(e, "QueryParameters.city is required");
}

#[tokio::test]
async fn choices_and_errors() {
    let k = kit(json!({"selectedEndpoints": "[\"note\",\"error\"]", "selectedServer": "http://localhost:1", "returnDirect": true}))
        .await
        .unwrap();
    assert_eq!((k.operations.len(), k.return_direct), (1, true));
    let (_, url, _) = k
        .prepared(&k.operations[0], &json!({"RequestBody": "x"}))
        .unwrap();
    assert_eq!(url, "http://localhost:1/note");
    // First version of the node.
    let old = map(json!({"yamlFile": file(EVENTS)}));
    assert_eq!(Toolkit::new(&old).await.unwrap().operations.len(), 6);

    for (config, expected) in [
        (json!({"selectedEndpoints": ["gone"]}), "none of the chosen"),
        (
            json!({"headers": "Bearer"}),
            "Headers must be a JSON object",
        ),
        (json!({"selectedServer": "/v1"}), "type it in Server"),
        (
            json!({"openApiFile": "FILE-STORAGE::a.yaml"}),
            "choose it again",
        ),
        (json!({"openApiFile": ""}), "File is required"),
        (json!({"inputType": "link"}), "Link is required"),
        (
            json!({"inputType": "link", "openApiLink": "file:///etc/passwd"}),
            "must start with http",
        ),
        (
            json!({"openApiFile": file("{\"swagger\": \"2.0\"}")}),
            "Swagger 2.0",
        ),
        (
            json!({"openApiFile": file("<html></html>")}),
            "not an OpenAPI 3",
        ),
        (
            json!({"openApiFile": file("{oops")}),
            "JSON file cannot be read",
        ),
        (
            json!({"openApiFile": file("a: [1")}),
            "YAML file cannot be read",
        ),
    ] {
        let e = kit(config.clone()).await.unwrap_err();
        assert!(e.contains(expected), "{config}: {e}");
    }
}

#[test]
fn hostile_files() {
    // Aliases that multiply: refused, or read without filling the memory.
    let mut bomb = String::from("openapi: 3.0.0\na0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
    for i in 1..12 {
        let line = vec![format!("*a{}", i - 1); 10].join(", ");
        bomb += &format!("a{i}: &a{i} [{line}]\n");
    }
    let e = Document::parse(&bomb, None).unwrap_err();
    assert!(e.contains("YAML"), "{e}");

    // References that multiply, and one that never ends.
    let mut schemas = Map::new();
    for i in 0..12 {
        let next = json!({"$ref": format!("#/components/schemas/S{}", i + 1)});
        let all: Map<String, Value> = (0..10).map(|k| (format!("k{k}"), next.clone())).collect();
        schemas.insert(
            format!("S{i}"),
            json!({"type": "object", "properties": all}),
        );
    }
    schemas.insert("Loop".into(), json!({"$ref": "#/components/schemas/Loop"}));
    let content = |r: &str| json!({"content": {"application/json": {"schema": {"$ref": r}}}});
    let doc = json!({"openapi": "3.1.0", "components": {"schemas": schemas}, "paths": {
        "/a": {"post": {"requestBody": content("#/components/schemas/S0")}},
        "/b": {"post": {"requestBody": content("#/components/schemas/Loop")}},
        "/c": {"post": {"requestBody": content("http://127.0.0.1:9/private.json")}},
    }});
    let d = Document::parse(&doc.to_string(), None).unwrap();
    let ops = d.operations(&[]);
    assert_eq!(ops.len(), 3);
    assert!(ops.iter().all(|o| o.schema.to_string().len() < 200_000));
}

#[test]
fn the_form_no_longer_asks_for_javascript() {
    let all = include_str!("../../../../assets/nodes/catalog.json");
    assert!(all.contains("openAPIToolkit") && !all.contains("\"customCode\""));
}
