from http.server import BaseHTTPRequestHandler, HTTPServer
import json


def load_products(path="products.json"):
    with open(path) as handle:
        return json.load(handle)


def find_product(products, product_id):
    return next((product for product in products if product["id"] == product_id), None)


def in_stock(product):
    return product.get("stock", 0) > 0


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        products = load_products()
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(products).encode())


def main():
    HTTPServer(("127.0.0.1", 8000), Handler).serve_forever()
