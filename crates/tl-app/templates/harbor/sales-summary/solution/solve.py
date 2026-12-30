from collections import defaultdict
from decimal import Decimal

from openpyxl import Workbook, load_workbook

orders = load_workbook('/work/input/订单.xlsx', read_only=True).active
orders.reset_dimensions()
totals = defaultdict(Decimal)
for customer, amount in orders.iter_rows(min_row=2, values_only=True):
    totals[customer] += Decimal(str(amount))

result = Workbook()
result.active.append(['客户', '金额'])
for customer in sorted(totals):
    result.active.append([customer, totals[customer]])
result.save('/work/output/汇总.xlsx')
