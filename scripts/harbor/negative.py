"""Project-specific negative control. Only the worker sees the order file."""
import os
import shlex

from harbor.agents.nop import NopAgent


class WrongAmount(NopAgent):
    @staticmethod
    def name():
        return 'wrong-amount'

    async def run(self, instruction, environment, context):
        # Preserve the total while changing two customer amounts, even on ties.
        script = '''
from decimal import Decimal
from sys import argv
from openpyxl import Workbook, load_workbook
sums = {}
for customer, amount in load_workbook('/work/input/订单.xlsx').active.values:
    if customer == '客户' and amount == '金额':
        continue
    sums[customer] = sums.get(customer, Decimal(0)) + Decimal(str(amount))
a, b = list(sums)[:2]
if sums[a] != sums[b]:
    sums[a], sums[b] = sums[b], sums[a]
else:
    sums[a] += Decimal('0.01')
    sums[b] -= Decimal('0.01')
book = Workbook()
book.active.append(['客户', '金额'])
for row in sums.items():
    book.active.append(row)
book.save('/work/output/' + argv[1])
'''
        command = shlex.join(['python', '-c', script, os.environ['TL_OUTPUT_NAME']])
        result = await environment.exec(command=command)
        if result.return_code != 0:
            raise RuntimeError('Unable to generate negative control')
