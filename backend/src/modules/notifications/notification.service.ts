import { supabase } from '../../config/supabase.js';
import { redisCache } from '../../config/redis.js';
import { logger } from '../../shared/utils/logger.js';
import { realtimeService } from '../../services/realtime.service.js';
import { normalizeStellarAddress } from '../../shared/utils/validators.js';

function canonicalAddress(address: string): string {
  return normalizeStellarAddress(address) ?? address.trim().toUpperCase();
}

export type NotificationInterval = '7d' | '3d' | '24h' | '2h';

export interface NotificationPreferences {
  intervals: {
    '7d': boolean;
    '3d': boolean;
    '24h': boolean;
    '2h': boolean;
  };
  channels: {
    in_app: boolean;
    browser_push: boolean;
    telegram: boolean;
  };
  telegramChatId: string;
}

export const DEFAULT_NOTIFICATION_PREFERENCES: NotificationPreferences = {
  intervals: { '7d': true, '3d': true, '24h': true, '2h': false },
  channels: { in_app: true, browser_push: false, telegram: false },
  telegramChatId: '',
};

export function normalizeNotificationPreferences(input: any): NotificationPreferences {
  const source = input?.preferences && typeof input.preferences === 'object' ? input.preferences : input;
  return {
    intervals: {
      '7d': source?.intervals?.['7d'] ?? DEFAULT_NOTIFICATION_PREFERENCES.intervals['7d'],
      '3d': source?.intervals?.['3d'] ?? DEFAULT_NOTIFICATION_PREFERENCES.intervals['3d'],
      '24h': source?.intervals?.['24h'] ?? DEFAULT_NOTIFICATION_PREFERENCES.intervals['24h'],
      '2h': source?.intervals?.['2h'] ?? DEFAULT_NOTIFICATION_PREFERENCES.intervals['2h'],
    },
    channels: {
      in_app: source?.channels?.in_app ?? DEFAULT_NOTIFICATION_PREFERENCES.channels.in_app,
      browser_push: source?.channels?.browser_push ?? DEFAULT_NOTIFICATION_PREFERENCES.channels.browser_push,
      telegram: source?.channels?.telegram ?? DEFAULT_NOTIFICATION_PREFERENCES.channels.telegram,
    },
    telegramChatId: String(source?.telegramChatId ?? source?.telegram_chat_id ?? '').trim(),
  };
}

/**
 * Loads a recipient's effective notification preferences from Supabase (with Redis cache fallback)
 * and merges them with defaults (#367).
 */
export async function getUserNotificationPreferences(recipientAddress: string): Promise<NotificationPreferences> {
  try {
    const query = supabase
      .from('users')
      .select('notification_preferences')
      .eq('stellar_address', recipientAddress);

    if (query && typeof (query as any).maybeSingle === 'function') {
      const { data, error } = await (query as any).maybeSingle();
      if (!error && data?.notification_preferences) {
        return normalizeNotificationPreferences(data.notification_preferences);
      }
    }
  } catch (err) {
    logger.warn(`Could not read notification_preferences from DB for ${recipientAddress}:`, err);
  }

  try {
    const cached = await redisCache.get(`notification-prefs:${recipientAddress}`);
    if (cached) {
      return normalizeNotificationPreferences(JSON.parse(cached));
    }
  } catch {
    // fall through to defaults
  }

  return normalizeNotificationPreferences(DEFAULT_NOTIFICATION_PREFERENCES);
}

/**
 * Sends an outbound Telegram Bot API message with a timeout guard and single retry (#367).
 * Never throws; returns true if delivered, false otherwise.
 */
export async function sendTelegramAlert(
  chatId: string,
  text: string,
  options: { timeoutMs?: number; maxAttempts?: number; retryDelayMs?: number } = {}
): Promise<boolean> {
  const token = process.env.TELEGRAM_BOT_TOKEN;
  if (!token || !chatId.trim()) {
    return false;
  }

  const timeoutMs = options.timeoutMs ?? 5000;
  const maxAttempts = options.maxAttempts ?? 2;
  const retryDelayMs = options.retryDelayMs ?? 25;
  const url = `https://api.telegram.org/bot${token}/sendMessage`;

  for (let attempt = 1; attempt <= maxAttempts; attempt++) {
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
      const response = await fetch(url, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          chat_id: chatId.trim(),
          text,
          disable_web_page_preview: true,
        }),
        signal: controller.signal,
      });

      if (response.ok) {
        return true;
      }

      logger.warn(`Telegram webhook returned HTTP ${response.status} (attempt ${attempt}/${maxAttempts})`);
      if (response.status < 500 || attempt === maxAttempts) {
        return false;
      }
    } catch (err: any) {
      logger.warn(`Telegram webhook dispatch failed (attempt ${attempt}/${maxAttempts}): ${err?.message || err}`);
      if (attempt === maxAttempts) {
        return false;
      }
    } finally {
      clearTimeout(timer);
    }

    if (retryDelayMs > 0) {
      await new Promise((resolve) => setTimeout(resolve, retryDelayMs));
    }
  }

  return false;
}

export interface CreateNotificationInput {
  recipient_address: string;
  sender_address?: string;
  project_id?: string;
  type: string;
  title: string;
  message: string;
  link?: string;
  /** Optional timelock interval key ('7d' | '3d' | '24h' | '2h') gated by user preferences (#367). */
  interval?: NotificationInterval;
}

export function buildProjectLink(projectId: string): string {
  return `/projects/${projectId}`;
}

export async function dispatchNotification(input: CreateNotificationInput) {
  if (!input.recipient_address || !input.title || !input.message) {
    logger.warn('Skipping notification creation: missing required fields');
    return null;
  }

  const recipientAddress = canonicalAddress(input.recipient_address);
  const senderAddress = input.sender_address ? canonicalAddress(input.sender_address) : null;
  const prefs = await getUserNotificationPreferences(recipientAddress);

  if (input.interval && !prefs.intervals[input.interval]) return null;

  let createdNotification = null;
  if (prefs.channels.in_app) {
    const { data, error } = await supabase
      .from('notifications')
      .insert([{
        recipient_address: recipientAddress,
        sender_address: senderAddress,
        project_id: input.project_id || null,
        type: input.type,
        title: input.title,
        message: input.message,
        link: input.link || null,
        is_read: false,
      }])
      .select('*')
      .single();

    if (error) throw error;
    createdNotification = data;
    try {
      realtimeService.broadcastToUser(recipientAddress, 'notification', data);
    } catch (error) {
      logger.warn('Failed to broadcast notification via SSE:', error);
    }
  }

  if (prefs.channels.telegram && prefs.telegramChatId) {
    const formatted = [
      `🔔 ${input.title}`,
      input.message,
      input.link ? `Link: ${input.link}` : null,
    ].filter(Boolean).join('\n');
    await sendTelegramAlert(prefs.telegramChatId, formatted);
  }

  return createdNotification;
}

export async function createNotification(input: CreateNotificationInput) {
  try {
    return await dispatchNotification(input);
  } catch (error) {
    logger.error('Unexpected error creating notification:', error);
    return null;
  }
}

export async function getUserNotifications(recipientAddress: string, limit = 50) {
  const canonical = canonicalAddress(recipientAddress);
  try {
    const boundedLimit = Math.min(Math.max(Number(limit) || 50, 1), 100);
    const { data: notifications, error } = await supabase
      .from('notifications')
      .select('*')
      .eq('recipient_address', canonical)
      .order('created_at', { ascending: false })
      .limit(boundedLimit);

    if (error) {
      logger.error(`Error fetching notifications for ${recipientAddress}:`, error);
      throw error;
    }

    const { count: unreadCount, error: countError } = await supabase
      .from('notifications')
      .select('id', { count: 'exact', head: true })
      .eq('recipient_address', recipientAddress)
      .eq('is_read', false);

    if (countError) throw countError;

    return {
      notifications: notifications || [],
      unreadCount: unreadCount ?? 0,
    };
  } catch (err) {
    logger.error('Unexpected error fetching user notifications:', err);
    throw err;
  }
}

export async function markAsRead(id: string, userAddress?: string) {
  try {
    if (userAddress) {
      // Check notification ownership before updating
      const { data: existing, error: fetchErr } = await supabase
        .from('notifications')
        .select('recipient_address')
        .eq('id', id)
        .maybeSingle();

      if (fetchErr) throw fetchErr;
      if (!existing) return null;

      if (existing.recipient_address.toUpperCase() !== userAddress.toUpperCase()) {
        const error: any = new Error('Forbidden: You can only update your own notifications');
        error.status = 403;
        throw error;
      }
    }

    const { data, error } = await supabase
      .from('notifications')
      .update({ is_read: true })
      .eq('id', id)
      .select('*')
      .single();

    if (error) {
      logger.error(`Error marking notification ${id} as read:`, error);
      throw error;
    }

    return data;
  } catch (err) {
    logger.error('Unexpected error marking notification as read:', err);
    throw err;
  }
}

export async function markAllAsRead(recipientAddress: string) {
  try {
    const { data, error } = await supabase
      .from('notifications')
      .update({ is_read: true })
      .eq('recipient_address', recipientAddress)
      .eq('is_read', false)
      .select('*');

    if (error) {
      logger.error(`Error marking all notifications as read for ${recipientAddress}:`, error);
      throw error;
    }

    return data;
  } catch (err) {
    logger.error('Unexpected error marking all notifications as read:', err);
    throw err;
  }
}

export async function deleteNotification(id: string, userAddress?: string) {
  try {
    if (userAddress) {
      // Check notification ownership before deleting
      const { data: existing, error: fetchErr } = await supabase
        .from('notifications')
        .select('recipient_address')
        .eq('id', id)
        .maybeSingle();

      if (fetchErr) throw fetchErr;
      if (!existing) return false;

      if (existing.recipient_address.toUpperCase() !== userAddress.toUpperCase()) {
        const error: any = new Error('Forbidden: You can only delete your own notifications');
        error.status = 403;
        throw error;
      }
    }

    const { error } = await supabase
      .from('notifications')
      .delete()
      .eq('id', id);

    if (error) {
      logger.error(`Error deleting notification ${id}:`, error);
      throw error;
    }

    return true;
  } catch (err) {
    logger.error('Unexpected error deleting notification:', err);
    throw err;
  }
}
