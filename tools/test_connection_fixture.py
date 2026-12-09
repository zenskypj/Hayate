"""The metric must count accepted sockets, not equate requests with connections."""

from concurrent.futures import ThreadPoolExecutor
import http.client
import unittest

from measure_connections import serving


def get(connection, path):
    connection.request("GET", path)
    response = connection.getresponse()
    assert response.status == 200
    return response.read()


class ConnectionFixture(unittest.TestCase):
    def test_keep_alive_reuses_the_same_accepted_socket(self):
        with serving(assets=3, delay=0) as server:
            connection = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=3)
            for path in ("/", "/asset-0.css", "/asset-1.js", "/asset-2.png"):
                get(connection, "/run/test" + path)
            connection.close()
            result = server.snapshot("test")
            self.assertEqual(result["tcp_connections"], 1)
            self.assertEqual(result["requests"], 4)
            self.assertEqual(result["missing"], [])
            self.assertEqual(result["tls_handshakes"], 0)

    def test_connection_close_is_a_distinct_negative_control(self):
        with serving(assets=3, delay=0, close=True) as server:
            connection = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=3)
            for path in ("/", "/asset-0.css", "/asset-1.js", "/asset-2.png"):
                get(connection, "/run/test" + path)
            connection.close()
            result = server.snapshot("test")
            self.assertEqual(result["tcp_connections"], 4)
            self.assertEqual(result["missing"], [])

    def test_separate_clients_and_missing_assets_remain_visible(self):
        with serving(assets=3, delay=0) as server:
            def client(index):
                connection = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=3)
                get(connection, f"/run/test/asset-{index}.{'css' if index == 0 else 'js'}")
                connection.close()
            with ThreadPoolExecutor(max_workers=2) as pool:
                list(pool.map(client, (0, 1)))
            result = server.snapshot("test")
            self.assertEqual(result["tcp_connections"], 2)
            self.assertEqual(result["missing"], ["/", "/asset-2.png"])


if __name__ == "__main__":
    unittest.main()
