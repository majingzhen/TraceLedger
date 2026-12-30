from decimal import Decimal
from pathlib import Path
from xml.etree.ElementTree import ParseError
from zipfile import BadZipFile

from openpyxl import load_workbook
from openpyxl.utils.exceptions import InvalidFileException


def grade(path, orders):
    orders.reset_dimensions()
    expected = {}
    for customer, amount in orders.iter_rows(min_row=2, values_only=True):
        expected[customer] = expected.get(customer, 0) + int(Decimal(str(amount)) * 100)
    if not path.is_file() or path.is_symlink() or path.stat().st_size > 8 * 1024 * 1024:
        return 0
    book = None
    try:
        book = load_workbook(path, read_only=True)
        if len(book.sheetnames) != 1:
            return 0
        sheet = book.active
        sheet.reset_dimensions()
        rows = sheet.values
        if next(rows, None) != ('客户', '金额'):
            return 0
        found = {}
        for customer, amount in rows:
            if customer not in expected or customer in found or type(amount) not in (int, float):
                return 0
            cents = Decimal(str(amount)) * 100
            if not cents.is_finite() or cents != expected[customer]:
                return 0
            found[customer] = int(cents)
        return int(found == expected and sum(found.values()) == sum(expected.values()))
    except (BadZipFile, InvalidFileException, ParseError, ValueError, KeyError, TypeError):
        return 0
    finally:
        if book is not None:
            book.close()


if __name__ == '__main__':
    source = load_workbook(Path(__file__).with_name('订单.xlsx'), read_only=True)
    print(grade(Path('/work/output/汇总.xlsx'), source.active))
