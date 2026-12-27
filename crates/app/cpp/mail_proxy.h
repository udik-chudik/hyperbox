#pragma once

#include <QSettings>
#include <QString>

// Read the same INI keys as Main.qml on the mail startup worker. QML can load
// after the first sync has started. Only an explicit off or a missing setting
// means direct access, never a read error.
inline QString hyperbox_mail_proxy(const QString &file) {
    QSettings settings(file, QSettings::IniFormat);
    const auto enabled = settings.value(QStringLiteral("advanced/mailProxyEnabled"), false).toString();
    const auto endpoint = settings.value(QStringLiteral("advanced/mailProxyAddress"),
                                         QStringLiteral("127.0.0.1:10808")).toString();
    if (settings.status() != QSettings::NoError)
        return QStringLiteral("invalid");
    if (enabled == QStringLiteral("false"))
        return {};
    if (enabled != QStringLiteral("true") || endpoint.isEmpty())
        return QStringLiteral("invalid");
    return endpoint;
}

// The first account needs this setting before the Settings page is available.
inline bool hyperbox_save_mail_proxy(const QString &file, const QString &address) {
    QSettings settings(file, QSettings::IniFormat);
    if (!address.isEmpty())
        settings.setValue(QStringLiteral("advanced/mailProxyAddress"), address);
    settings.setValue(QStringLiteral("advanced/mailProxyEnabled"), !address.isEmpty());
    settings.sync();
    return settings.status() == QSettings::NoError;
}
