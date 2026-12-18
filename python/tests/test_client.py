import pickle
import unittest
from typing import Any, cast

from ergodis import ErgodisNotFoundError, ErgodisTypeError
from ergodis._binary import executable
from ergodis.character import CharacterSumQuery, Polynomial
from ergodis.client import Client, ErgodisRpcError


def _has_worker() -> bool:
    try:
        executable("ergodis-rpc", "ERGODIS_RPC_BIN")
    except ErgodisNotFoundError:
        return False
    return True


class StrictTypeTests(unittest.TestCase):
    def test_nothing_is_converted_in_silence(self):
        class Fraction:
            def __int__(self) -> int:
                return 0

        wrong: list[Any] = [
            [0.5, 1], [1.0], [True], [None], ["3"], [Fraction()], "35", b"35", {1, 2}, {1: 2}, 5,
        ]
        for coefficients in wrong:
            with self.assertRaises(ErgodisTypeError):
                Polynomial(coefficients)
            with self.assertRaises(ErgodisTypeError):
                CharacterSumQuery("S", coefficients)
        with self.assertRaises(ErgodisTypeError) as caught:
            Polynomial(wrong[0])
        self.assertEqual(caught.exception.path, ("coefficients", 0))
        name: Any = 5
        with self.assertRaises(ErgodisTypeError):
            CharacterSumQuery(name, [1])
        twists: list[Any] = [(1, 0.5), (True, 1), "12", (1, 2, 3)]
        for twist in twists:
            with self.assertRaises(ErgodisTypeError):
                CharacterSumQuery("S", [1], twist=twist)

    def test_integers_of_any_size_stay_exact(self):
        self.assertEqual(Polynomial(n for n in (10**5000, -1)).coefficients, (10**5000, -1))


@unittest.skipUnless(_has_worker(), "needs a built ergodis-rpc executable")
class ClientTests(unittest.TestCase):
    def test_pythonic_field_api_batching_bigints_and_error_recovery(self):
        class SympyLikePolynomial:
            def all_coeffs(self) -> list[int]:
                return [36, -108, 213, -246, 213, -108, 36]

        phi = Polynomial([36, -108, 213, -246, 213, -108, 36])
        self.assertEqual(Polynomial.from_sympy(SympyLikePolynomial()), phi)
        descended = Polynomial([36, -108, 105, -36])
        with Client() as client:
            methods = client.discover()["methods"]
            self.assertIn("character_sum.census", cast(list[object], methods))
            character = client.GF(5).quadratic_character
            batch = character.sum_many(
                [
                    CharacterSumQuery("S", phi),
                    CharacterSumQuery("S1", descended),
                    CharacterSumQuery("S2", descended, twist=(1, -4)),
                ]
            )
            self.assertEqual([result.census.value for result in batch.results], [2, -1, 3])
            self.assertEqual(batch["S"].total, 5)
            orders: list[Any] = [5.0, True, "5"]
            for order in orders:
                with self.assertRaises(ErgodisTypeError):
                    client.GF(order)
            with self.assertRaises(ErgodisRpcError) as caught:
                client.GF(9).quadratic_character.sum([1])
            copied = pickle.loads(pickle.dumps(caught.exception))
            self.assertEqual(str(copied), str(caught.exception))
            self.assertEqual(copied.code, caught.exception.code)
            huge_square = 7 * 10**100 + 1
            self.assertEqual(client.GF(7).quadratic_character.sum([huge_square]).value, 7)


if __name__ == "__main__":
    unittest.main()
