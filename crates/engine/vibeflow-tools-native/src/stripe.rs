//! Stripe tools: customers, products, prices, payment links, invoices and balance.
//!
//! No function charges a card nor sends an e-mail: an invoice is sent by a person, from Stripe.

use crate::account::{AccountTool, Action, Arg, Service, kept};
use crate::{arg_str, arg_u64};
use reqwest::{Method, Url};
use serde_json::{Map, Value, json};
use vibeflow_node_api::NodeError;
use vibeflow_node_api::runtime::ToolCallContext;

pub const STRIPE: &str = "stripeAgentTool";
pub const STRIPE_API: &str = "https://api.stripe.com";
/// The fields below are those of this version, whatever the version of the account.
pub(crate) const VERSION: &str = "2026-12-16.endive";

const fn text(name: &'static str, description: &'static str) -> Arg {
    (name, "string", description, false)
}

const fn needed(name: &'static str, description: &'static str) -> Arg {
    (name, "string", description, true)
}

const fn switch(name: &'static str, description: &'static str) -> Arg {
    (name, "boolean", description, false)
}

const LIMIT: Arg = (
    "limit",
    "integer",
    "Number of results, 100 at most (default 10)",
    false,
);
const AFTER: Arg = text(
    "startingAfter",
    "Id of the last result already read, to read the next ones",
);
const CUSTOMER: Arg = needed("customer", "Id of the customer (cus_...)");
const ONE_CUSTOMER: Arg = text("customer", "Only those of this customer (cus_...)");
const PRODUCT: Arg = needed("product", "Id of the product (prod_...)");
const PRICE: Arg = needed("price", "Id of the price (price_...)");
const INVOICE: Arg = needed("invoice", "Id of the invoice (in_...)");
const EMAIL: Arg = text("email", "Email address");
const PHONE: Arg = text("phone", "Telephone number");
const DESCRIPTION: Arg = text("description", "Description");
const NICKNAME: Arg = text("nickname", "Name of the price, hidden from the customers");
const ACTIVE: Arg = switch("active", "false: it can no longer be used");
const ONLY_ACTIVE: Arg = switch(
    "active",
    "true: only the active ones; false: only the others",
);
const DAYS: Arg = (
    "daysUntilDue",
    "integer",
    "Days the customer has to pay (default 30)",
    false,
);
const REDIRECT: Arg = text(
    "redirectUrl",
    "Page shown after the payment, instead of the one of Stripe",
);
const AMOUNT: &str = "Amount as a whole number in the smallest unit of the currency: 1250 for 12.50 EUR, 500 for 500 JPY";
const CURRENCY: &str = "Currency in three letters, such as eur";

const CUSTOMERS: &[Action] = &[
    Action {
        action: "create",
        function: "create_customer",
        description: "Creates a customer",
        args: &[
            needed("name", "Name of the customer"),
            EMAIL,
            PHONE,
            DESCRIPTION,
        ],
    },
    Action {
        action: "update",
        function: "update_customer",
        description: "Changes a customer. Give only what changes.",
        args: &[
            CUSTOMER,
            text("name", "New name"),
            EMAIL,
            PHONE,
            DESCRIPTION,
        ],
    },
    Action {
        action: "read",
        function: "list_customers",
        description: "Lists the customers, the latest first",
        args: &[
            text(
                "email",
                "Only the customers with exactly this address, capitals included",
            ),
            LIMIT,
            AFTER,
        ],
    },
];

const PRODUCTS: &[Action] = &[
    Action {
        action: "create",
        function: "create_product",
        description: "Creates a product. Its price is created next, by create_price.",
        args: &[needed("name", "Name of the product"), DESCRIPTION],
    },
    Action {
        action: "update",
        function: "update_product",
        description: "Changes a product. Give only what changes.",
        args: &[
            PRODUCT,
            text("name", "New name"),
            DESCRIPTION,
            text("defaultPrice", "Id of its usual price (price_...)"),
            ACTIVE,
        ],
    },
    Action {
        action: "read",
        function: "list_products",
        description: "Lists the products, the latest first",
        args: &[ONLY_ACTIVE, LIMIT, AFTER],
    },
];

const PRICES: &[Action] = &[
    Action {
        action: "create",
        function: "create_price",
        description: "Creates a price of a product, paid once or at each period",
        args: &[
            PRODUCT,
            ("unitAmount", "integer", AMOUNT, true),
            needed("currency", CURRENCY),
            text(
                "interval",
                "day, week, month or year, for a subscription. Empty: paid once.",
            ),
            NICKNAME,
        ],
    },
    Action {
        action: "update",
        function: "update_price",
        description: "Changes the name of a price or stops it. An amount cannot change: create another price.",
        args: &[PRICE, NICKNAME, ACTIVE],
    },
    Action {
        action: "read",
        function: "list_prices",
        description: "Lists the prices, the latest first",
        args: &[
            text("product", "Only those of this product (prod_...)"),
            ONLY_ACTIVE,
            LIMIT,
            AFTER,
        ],
    },
];

const LINKS: &[Action] = &[
    Action {
        action: "create",
        function: "create_payment_link",
        description: "Creates the address of a page where anyone can pay for a price",
        args: &[
            PRICE,
            (
                "quantity",
                "integer",
                "Number of units sold (default 1)",
                false,
            ),
            REDIRECT,
        ],
    },
    Action {
        action: "update",
        function: "update_payment_link",
        description: "Stops a payment link, opens it again, or changes the page shown after the payment",
        args: &[
            needed("paymentLink", "Id of the payment link (plink_...)"),
            ACTIVE,
            REDIRECT,
        ],
    },
    Action {
        action: "read",
        function: "list_payment_links",
        description: "Lists the payment links, the latest first",
        args: &[ONLY_ACTIVE, LIMIT, AFTER],
    },
];

const INVOICES: &[Action] = &[
    Action {
        action: "create",
        function: "create_invoice",
        description: "Creates an empty draft invoice. Then add its lines with create_invoice_item and its id.",
        args: &[
            CUSTOMER,
            DAYS,
            DESCRIPTION,
            switch(
                "includePendingItems",
                "true: takes the invoice items of the customer that have no invoice yet",
            ),
        ],
    },
    Action {
        action: "update",
        function: "update_invoice",
        description: "Changes a draft invoice",
        args: &[INVOICE, DAYS, DESCRIPTION],
    },
    Action {
        action: "update",
        function: "finalize_invoice",
        description: "Makes a draft invoice final: its amounts can no longer change. It is not sent: the answer gives its address.",
        args: &[INVOICE],
    },
    Action {
        action: "read",
        function: "list_invoices",
        description: "Lists the invoices, the latest first",
        args: &[
            ONE_CUSTOMER,
            text("status", "draft, open, paid, uncollectible or void"),
            LIMIT,
            AFTER,
        ],
    },
];

const ITEMS: &[Action] = &[
    Action {
        action: "create",
        function: "create_invoice_item",
        description: "Adds a line to an invoice: a price, or an amount with its currency",
        args: &[
            CUSTOMER,
            text(
                "invoice",
                "Id of the draft invoice (in_...). Empty: the line waits for the next invoice.",
            ),
            text("price", "Id of a price paid once (price_...)"),
            (
                "quantity",
                "integer",
                "Number of units of the price (default 1)",
                false,
            ),
            ("amount", "integer", AMOUNT, false),
            text("currency", CURRENCY),
            DESCRIPTION,
        ],
    },
    Action {
        action: "update",
        function: "update_invoice_item",
        description: "Changes a line of a draft invoice. Give only what changes.",
        args: &[
            needed("invoiceItem", "Id of the line (ii_...)"),
            ("amount", "integer", AMOUNT, false),
            (
                "quantity",
                "integer",
                "Number of units, for a line with a price",
                false,
            ),
            DESCRIPTION,
        ],
    },
    Action {
        action: "read",
        function: "list_invoice_items",
        description: "Lists the lines of the invoices, the latest first",
        args: &[
            ONE_CUSTOMER,
            text("invoice", "Only those of this invoice (in_...)"),
            switch("pending", "true: only those that have no invoice yet"),
            LIMIT,
            AFTER,
        ],
    },
];

const BALANCE: &[Action] = &[Action {
    action: "read",
    function: "retrieve_balance",
    description: "Reads the balance of the account: available, and on its way",
    args: &[],
}];

pub(crate) static SERVICE: Service = Service {
    node: STRIPE,
    label: "Stripe",
    host: "Stripe",
    base: |env, _| format!("{}/v1", env.stripe_api.trim_end_matches('/')),
    type_input: "",
    kinds: &[
        ("paymentLinks", "paymentLinks", LINKS),
        ("products", "products", PRODUCTS),
        ("prices", "prices", PRICES),
        ("balance", "balance", BALANCE),
        ("invoiceItems", "invoiceItems", ITEMS),
        ("invoices", "invoices", INVOICES),
        ("customers", "customers", CUSTOMERS),
    ],
    input: |_, _| String::new(),
};

/// What an answer keeps.
const FIELDS: &[&str] = &[
    "id",
    "name",
    "nickname",
    "email",
    "phone",
    "description",
    "number",
    "status",
    "active",
    "customer",
    "customer_email",
    "invoice",
    "product",
    "default_price",
    "type",
    "unit_amount",
    "unit_amount_decimal",
    "amount",
    "quantity",
    "amount_due",
    "amount_paid",
    "amount_remaining",
    "total",
    "currency",
    "url",
    "hosted_invoice_url",
    "invoice_pdf",
    "livemode",
];

fn shown(v: &Value) -> Value {
    let mut m: Map<String, Value> = FIELDS
        .iter()
        .map(|k| (k.to_string(), v[k].clone()))
        .collect();
    for k in ["created", "date", "due_date"] {
        let day = v[k]
            .as_i64()
            .and_then(|s| chrono::DateTime::from_timestamp(s, 0));
        m.insert(k.into(), json!(day.map(|d| d.to_rfc3339())));
    }
    for k in ["interval", "interval_count"] {
        m.insert(k.into(), v["recurring"][k].clone());
    }
    m.insert(
        "price".into(),
        v["pricing"]["price_details"]["price"].clone(),
    );
    kept(Value::Object(m))
}

/// Form sent to Stripe: only the values that are given.
struct Form<'a> {
    t: &'a AccountTool,
    args: &'a Value,
    pairs: Vec<(&'static str, String)>,
}

impl Form<'_> {
    fn text(mut self, field: &'static str, arg: &str) -> Self {
        let v = arg_str(self.args, arg);
        if !v.trim().is_empty() {
            self.pairs.push((field, v.trim().into()));
        }
        self
    }

    /// A number that is not whole is refused: an amount is never rounded.
    fn whole(mut self, field: &'static str, arg: &str) -> Result<Self, NodeError> {
        let v = arg_str(self.args, arg);
        if !v.trim().is_empty() {
            let n: i64 = v.trim().parse().map_err(|_| {
                self.t.error(format!(
                    "{arg} must be a whole number, not '{v}'. An amount is in the smallest unit of its currency: 1250 for 12.50 EUR."
                ))
            })?;
            self.pairs.push((field, n.to_string()));
        }
        Ok(self)
    }

    fn set(mut self, field: &'static str, value: &str) -> Self {
        self.pairs.push((field, value.into()));
        self
    }

    fn has(&self, field: &str) -> bool {
        self.pairs.iter().any(|p| p.0 == field)
    }

    async fn post(self, path: &[&str], ctx: &ToolCallContext) -> Result<Value, NodeError> {
        let mut form = Url::parse("http://form").map_err(|e| self.t.error(e))?;
        form.query_pairs_mut().extend_pairs(&self.pairs);
        let body = form.query().unwrap_or("").as_bytes().to_vec();
        let kind = "application/x-www-form-urlencoded".to_string();
        let url = self.t.url(path, &[])?;
        let data = self
            .t
            .exchange(Method::POST, url, Some((kind, body)), ctx)
            .await?;
        Ok(shown(&serde_json::from_slice(&data).unwrap_or(Value::Null)))
    }

    /// Changes an object. Nothing to change is an error of the model.
    async fn change(
        self,
        path: &str,
        arg: &str,
        ctx: &ToolCallContext,
    ) -> Result<Value, NodeError> {
        if self.pairs.is_empty() {
            return Err(self.t.error("give at least one value to change"));
        }
        let id = arg_str(self.args, arg);
        self.post(&[path, id.trim()], ctx).await
    }

    async fn list(self, path: &str, ctx: &ToolCallContext) -> Result<Value, NodeError> {
        let limit = arg_u64(self.args, "limit").unwrap_or(10).clamp(1, 100);
        let form = self
            .set("limit", &limit.to_string())
            .text("starting_after", "startingAfter");
        let v = form.t.get(&[path], &form.pairs, ctx).await?;
        let rows: Vec<Value> = v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .map(shown)
            .collect();
        Ok(json!({"count": rows.len(), "more": v["has_more"] == true, path: rows}))
    }
}

pub(crate) async fn run(
    t: &AccountTool,
    args: &Value,
    ctx: &ToolCallContext,
) -> Result<Value, NodeError> {
    let f = Form {
        t,
        args,
        pairs: vec![],
    };
    match t.action.function {
        "create_customer" | "update_customer" => {
            let f = f
                .text("name", "name")
                .text("email", "email")
                .text("phone", "phone")
                .text("description", "description");
            if t.action.action == "create" {
                f.post(&["customers"], ctx).await
            } else {
                f.change("customers", "customer", ctx).await
            }
        }
        "list_customers" => f.text("email", "email").list("customers", ctx).await,
        "create_product" => {
            let f = f.text("name", "name").text("description", "description");
            f.post(&["products"], ctx).await
        }
        "update_product" => {
            let f = f.text("name", "name").text("description", "description");
            let f = f
                .text("default_price", "defaultPrice")
                .text("active", "active");
            f.change("products", "product", ctx).await
        }
        "list_products" => f.text("active", "active").list("products", ctx).await,
        "create_price" => {
            let currency = arg_str(args, "currency").trim().to_lowercase();
            let f = f
                .text("product", "product")
                .whole("unit_amount", "unitAmount")?
                .set("currency", &currency)
                .text("recurring[interval]", "interval")
                .text("nickname", "nickname");
            f.post(&["prices"], ctx).await
        }
        "update_price" => {
            let f = f.text("nickname", "nickname").text("active", "active");
            f.change("prices", "price", ctx).await
        }
        "list_prices" => {
            let f = f.text("product", "product").text("active", "active");
            f.list("prices", ctx).await
        }
        "create_payment_link" => {
            let mut f = f
                .text("line_items[0][price]", "price")
                .whole("line_items[0][quantity]", "quantity")?;
            if !f.has("line_items[0][quantity]") {
                f = f.set("line_items[0][quantity]", "1");
            }
            redirect(f).post(&["payment_links"], ctx).await
        }
        "update_payment_link" => {
            let f = redirect(f.text("active", "active"));
            f.change("payment_links", "paymentLink", ctx).await
        }
        "list_payment_links" => f.text("active", "active").list("payment_links", ctx).await,
        "create_invoice" => {
            // The customer pays from the page of the invoice: nothing is charged by itself.
            let mut f = f
                .text("customer", "customer")
                .set("collection_method", "send_invoice")
                .set("auto_advance", "false")
                .whole("days_until_due", "daysUntilDue")?
                .text("description", "description");
            if !f.has("days_until_due") {
                f = f.set("days_until_due", "30");
            }
            let pending = arg_str(args, "includePendingItems") == "true";
            let pending = if pending { "include" } else { "exclude" };
            f.set("pending_invoice_items_behavior", pending)
                .post(&["invoices"], ctx)
                .await
        }
        "update_invoice" => {
            let f = f
                .whole("days_until_due", "daysUntilDue")?
                .text("description", "description");
            f.change("invoices", "invoice", ctx).await
        }
        "finalize_invoice" => {
            let id = arg_str(args, "invoice");
            f.set("auto_advance", "false")
                .post(&["invoices", id.trim(), "finalize"], ctx)
                .await
        }
        "list_invoices" => {
            let f = f.text("customer", "customer").text("status", "status");
            f.list("invoices", ctx).await
        }
        "create_invoice_item" => {
            let f = f
                .text("customer", "customer")
                .text("invoice", "invoice")
                .text("pricing[price]", "price")
                .whole("quantity", "quantity")?
                .whole("amount", "amount")?
                .text("description", "description");
            let currency = arg_str(args, "currency").trim().to_lowercase();
            match (f.has("pricing[price]"), f.has("amount")) {
                (true, false) => f.post(&["invoiceitems"], ctx).await,
                (false, true) if f.has("quantity") => {
                    Err(t.error("quantity goes with a price: give the total as the amount"))
                }
                (false, true) if currency.is_empty() => {
                    Err(t.error("give the currency of the amount"))
                }
                (false, true) => {
                    f.set("currency", &currency)
                        .post(&["invoiceitems"], ctx)
                        .await
                }
                _ => Err(t.error("give a price, or an amount with its currency")),
            }
        }
        "update_invoice_item" => {
            let f = f
                .whole("amount", "amount")?
                .whole("quantity", "quantity")?
                .text("description", "description");
            f.change("invoiceitems", "invoiceItem", ctx).await
        }
        "list_invoice_items" => {
            let f = f
                .text("customer", "customer")
                .text("invoice", "invoice")
                .text("pending", "pending");
            f.list("invoiceitems", ctx).await
        }
        _ => {
            let v = t.get(&["balance"], &[], ctx).await?;
            let sums = |k: &str| -> Vec<Value> {
                let all = v[k].as_array().into_iter().flatten();
                all.map(|s| json!({"amount": s["amount"], "currency": s["currency"]}))
                    .collect()
            };
            Ok(
                json!({"available": sums("available"), "pending": sums("pending"), "livemode": v["livemode"]}),
            )
        }
    }
}

fn redirect(f: Form<'_>) -> Form<'_> {
    let f = f.text("after_completion[redirect][url]", "redirectUrl");
    if f.has("after_completion[redirect][url]") {
        f.set("after_completion[type]", "redirect")
    } else {
        f
    }
}
