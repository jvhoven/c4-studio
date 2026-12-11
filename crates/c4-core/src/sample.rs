//! A test fixture: a small but complete model of an online bookshop, with
//! every level, external systems, databases and implied relationships.

use crate::model::{Kind, Pos, Shape, Workspace};

pub fn sample_workspace() -> Workspace {
    let mut ws = Workspace::new("Bookshop (example)");
    ws.description = "Example model of an online bookshop. Replace it with your own.".into();

    let el = |ws: &mut Workspace, kind, name: &str, desc: &str, tech: &str, parent: Option<&str>| {
        let id = ws.add_element(kind, name, parent);
        let e = ws.element_mut(&id).unwrap();
        e.description = desc.into();
        e.technology = tech.into();
        id
    };

    let customer = el(&mut ws, Kind::Person, "Customer", "Someone who browses and buys books online.", "", None);
    let staff = el(&mut ws, Kind::Person, "Warehouse Staff", "Picks, packs and ships customer orders.", "", None);
    let shop = el(&mut ws, Kind::SoftwareSystem, "Bookshop", "Lets customers search the catalogue, order books and track deliveries.", "", None);
    let wms = el(&mut ws, Kind::SoftwareSystem, "Warehouse System", "Tracks stock and fulfils orders.", "", None);
    let pay = el(&mut ws, Kind::SoftwareSystem, "Payment Provider", "Handles card payments and refunds.", "", None);
    let mail = el(&mut ws, Kind::SoftwareSystem, "Email Service", "Delivers transactional email.", "", None);
    for id in [&wms, &pay, &mail] {
        ws.element_mut(id).unwrap().external = true;
    }

    let web = el(&mut ws, Kind::Container, "Web App", "Storefront that customers use in their browser.", "TypeScript, React", Some(&shop));
    let api = el(&mut ws, Kind::Container, "Store API", "Catalogue, basket and order logic behind a JSON API.", "Rust, Axum", Some(&shop));
    let db = el(&mut ws, Kind::Container, "Database", "Customers, orders and the book catalogue.", "PostgreSQL 17", Some(&shop));
    ws.element_mut(&db).unwrap().shape = Shape::Database;
    let search = el(&mut ws, Kind::Container, "Search Index", "Full-text search over titles, authors and blurbs.", "Meilisearch", Some(&shop));
    ws.element_mut(&search).unwrap().shape = Shape::Database;

    let catalog = el(&mut ws, Kind::Component, "Catalog Controller", "Book listing and search endpoints.", "Axum router", Some(&api));
    let orders = el(&mut ws, Kind::Component, "Order Controller", "Basket checkout and order status endpoints.", "Axum router", Some(&api));
    let search_client = el(&mut ws, Kind::Component, "Search Client", "Builds and runs search queries.", "meilisearch-sdk", Some(&api));
    let repo = el(&mut ws, Kind::Component, "Order Repository", "Reads and writes orders.", "sqlx", Some(&api));
    let pay_client = el(&mut ws, Kind::Component, "Payment Client", "Creates and confirms card payments.", "reqwest", Some(&api));

    let rel = |ws: &mut Workspace, s: &str, t: &str, desc: &str, tech: &str| {
        let id = ws.add_relationship(s, t, desc).unwrap();
        ws.relationship_mut(&id).unwrap().technology = tech.into();
    };
    rel(&mut ws, &customer, &web, "Browses and buys books", "HTTPS");
    rel(&mut ws, &staff, &wms, "Packs and ships orders", "");
    rel(&mut ws, &web, &catalog, "Fetches books", "JSON/HTTPS");
    rel(&mut ws, &web, &orders, "Places orders", "JSON/HTTPS");
    rel(&mut ws, &catalog, &search_client, "Searches with", "");
    rel(&mut ws, &orders, &repo, "Saves orders with", "");
    rel(&mut ws, &orders, &pay_client, "Takes payment with", "");
    rel(&mut ws, &search_client, &search, "Queries", "HTTP");
    rel(&mut ws, &repo, &db, "Reads and writes", "SQL/TCP");
    rel(&mut ws, &pay_client, &pay, "Charges cards", "HTTPS");
    rel(&mut ws, &api, &mail, "Sends order confirmations", "SMTP");
    rel(&mut ws, &api, &wms, "Sends orders to fulfil", "AMQP");

    let place = |ws: &mut Workspace, focus: Option<&str>, items: &[(&String, f32, f32)]| {
        for (id, x, y) in items {
            ws.set_position(focus, id, Pos::new(*x, *y));
        }
    };
    place(&mut ws, None, &[
        (&customer, 0.0, 0.0),
        (&staff, 660.0, 0.0),
        (&shop, 0.0, 280.0),
        (&wms, 660.0, 280.0),
        (&pay, -170.0, 560.0),
        (&mail, 170.0, 560.0),
    ]);
    place(&mut ws, Some(&shop), &[
        (&customer, 0.0, 0.0),
        (&web, 0.0, 280.0),
        (&api, 0.0, 560.0),
        (&db, -170.0, 840.0),
        (&search, 170.0, 840.0),
        (&pay, 520.0, 420.0),
        (&mail, 520.0, 700.0),
        (&wms, 520.0, 140.0),
    ]);
    place(&mut ws, Some(&api), &[
        (&web, 165.0, 0.0),
        (&catalog, 0.0, 280.0),
        (&orders, 330.0, 280.0),
        (&search_client, -150.0, 560.0),
        (&repo, 330.0, 560.0),
        (&pay_client, 660.0, 560.0),
        (&search, -150.0, 860.0),
        (&db, 330.0, 860.0),
        (&pay, 660.0, 860.0),
    ]);
    ws
}
