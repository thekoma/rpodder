// The old admin page is now Status (/status); Server settings sit behind the gear (/settings).
import { redirect } from '@sveltejs/kit';

export const load = () => {
  redirect(307, '/status');
};
