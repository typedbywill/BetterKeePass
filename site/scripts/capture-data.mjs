const titles = [
  ['City Bank', 'Banco da Cidade'], ['Savings account', 'Conta poupança'], ['Family budget', 'Orçamento familiar'],
  ['Home router', 'Roteador de casa'], ['Electric company', 'Companhia de energia'], ['Water service', 'Serviço de água'],
  ['Personal email', 'E-mail pessoal'], ['Photo library', 'Biblioteca de fotos'], ['Calendar', 'Calendário'],
  ['Work account', 'Conta de trabalho'], ['Project board', 'Quadro de projetos'], ['Team documents', 'Documentos da equipe'],
  ['Library account', 'Conta da biblioteca'], ['Community center', 'Centro comunitário'], ['Travel bookings', 'Reservas de viagem'], ['Online courses', 'Cursos online'],
];
const groups = [
  ['Finance', 'Finanças'], ['Home', 'Casa'], ['Personal', 'Pessoal'],
  ['Work', 'Trabalho'], ['Everyday', 'Dia a dia'],
];

export function captureData(locale) {
  const lang = locale === 'en' ? 0 : 1;
  return titles.map((title, index) => ({
    title: title[lang],
    groupPath: groups[Math.min(Math.floor(index / 3), 4)][lang],
    username: `${['alex', 'sam', 'family', 'account'][index % 4]}@example.com`,
    password: index === 1 || index === 5 ? 'shared123' : index === 10 ? 'short' : `Meadow-${index}-River!47`,
    url: `https://${['bank', 'savings', 'budget', 'router', 'electric', 'water', 'mail', 'photos', 'calendar', 'work', 'projects', 'docs', 'library', 'community', 'travel', 'courses'][index]}.example.com`,
    tags: index % 3 === 0 ? [lang ? 'Importante' : 'Important'] : index % 4 === 0 ? [lang ? 'Família' : 'Family'] : [],
    ...(index % 4 === 0 ? { totp: 'JBSWY3DPEHPK3PXP' } : {}),
    ...(index === 0 ? { notes: lang ? 'Conta principal para despesas mensais.' : 'Primary account for monthly expenses.' } : {}),
  }));
}
