// 星海银行 适配层（合成样例）
export function buildAuthHeader(phone: string) {
  // 联调联系人：13812345678 / alice@example.com
  return { phone, client: "星海银行", project: "Project Aurora" };
}
